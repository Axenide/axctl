package clipboard

import (
	"bytes"
	"context"
	"errors"
	"fmt"
	"os"
	"path/filepath"
	"reflect"
	"sync"
	"testing"
	"time"
)

func historyTestKey(context.Context, bool) ([]byte, error) {
	return bytes.Repeat([]byte{0x42}, 32), nil
}

func openTestHistory(t *testing.T, dir string, key KeyProvider) *History {
	t.Helper()
	h, err := OpenHistory(dir, key)
	if err != nil {
		t.Fatal(err)
	}
	t.Cleanup(func() {
		if err := h.Close(); err != nil {
			t.Error(err)
		}
	})
	return h
}

func TestHistoryPersistence(t *testing.T) {
	ctx := context.Background()
	dir := filepath.Join(t.TempDir(), "history")
	h := openTestHistory(t, dir, historyTestKey)
	date := time.Date(2026, 2, 3, 4, 5, 6, 0, time.FixedZone("test", 3600))
	formats := map[string][]byte{
		"text/x-history-test-private": []byte("private clipboard content to reject in an on-disk scan"),
		"image/x-history-test":        {1, 2, 3, 0},
	}
	if err := h.Add(ctx, formats, date); err != nil {
		t.Fatal(err)
	}
	if err := h.Close(); err != nil {
		t.Fatal(err)
	}
	h = openTestHistory(t, dir, historyTestKey)
	entries, err := h.List(ctx)
	if err != nil || len(entries) != 1 {
		t.Fatalf("list: %+v, %v", entries, err)
	}
	entry := entries[0]
	want := []Format{
		{MIMEType: "image/x-history-test", Size: 4, Checksum: checksum(formats["image/x-history-test"])},
		{MIMEType: "text/x-history-test-private", Size: len(formats["text/x-history-test-private"]), Checksum: checksum(formats["text/x-history-test-private"])},
	}
	if !entry.Date.Equal(date) || !validHex(entry.ID, 16) || !reflect.DeepEqual(entry.Formats, want) {
		t.Fatalf("entry: %+v", entry)
	}
	entry.Formats[0].MIMEType = "changed by caller"
	got, err := h.Read(ctx, entry.ID)
	if err != nil || !reflect.DeepEqual(got, formats) {
		t.Fatalf("read: %v, %v", got, err)
	}
	if _, err := h.Read(ctx, "../index"); err == nil {
		t.Fatal("accepted traversal ID")
	}
	files, err := os.ReadDir(dir)
	if err != nil || len(files) != 2 {
		t.Fatalf("files: %v, %v", files, err)
	}
	for _, file := range files {
		info, err := file.Info()
		if err != nil || info.Mode().Perm() != 0600 {
			t.Fatalf("file permissions for %s: %v, %v", file.Name(), info, err)
		}
		data, err := os.ReadFile(filepath.Join(dir, file.Name()))
		if err != nil {
			t.Fatal(err)
		}
		for _, secret := range []string{want[1].MIMEType, want[1].Checksum, string(formats[want[1].MIMEType]), "2026-02-03"} {
			if bytes.Contains(data, []byte(secret)) {
				t.Fatalf("plaintext %q in %s", secret, file.Name())
			}
		}
	}
}

func TestHistoryTamper(t *testing.T) {
	ctx := context.Background()
	for _, index := range []bool{false, true} {
		t.Run(fmt.Sprint(index), func(t *testing.T) {
			dir := filepath.Join(t.TempDir(), "history")
			h := openTestHistory(t, dir, historyTestKey)
			if err := h.Add(ctx, map[string][]byte{"text/plain": []byte("secret")}, time.Now()); err != nil {
				t.Fatal(err)
			}
			entries, err := h.List(ctx)
			if err != nil || len(entries) != 1 {
				t.Fatalf("list: %v, %v", entries, err)
			}
			id := entries[0].ID
			name := payloadName(id)
			if index {
				name = historyIndex
			}
			if err := h.Close(); err != nil {
				t.Fatal(err)
			}
			path := filepath.Join(dir, name)
			data, err := os.ReadFile(path)
			if err != nil {
				t.Fatal(err)
			}
			data[len(data)-1] ^= 1
			if err := os.WriteFile(path, data, 0600); err != nil {
				t.Fatal(err)
			}
			h = openTestHistory(t, dir, historyTestKey)
			list, err := h.List(ctx)
			if index && err == nil {
				t.Fatal("list accepted a tampered index")
			}
			if !index && (err != nil || len(list) != 1) {
				t.Fatalf("list should not read payloads: %v, %v", list, err)
			}
			if _, err := h.Read(ctx, id); err == nil {
				t.Fatal("read accepted tampered ciphertext")
			}
		})
	}
}

func TestHistoryKeyAvailability(t *testing.T) {
	ctx := context.Background()
	dir := filepath.Join(t.TempDir(), "history")
	var calls []bool
	providerErr := ErrSecretKeyNotFound
	h := openTestHistory(t, dir, func(ctx context.Context, create bool) ([]byte, error) {
		calls = append(calls, create)
		if providerErr != nil {
			return nil, providerErr
		}
		return historyTestKey(ctx, create)
	})
	if len(calls) != 0 {
		t.Fatal("open contacted keyring")
	}
	if entries, err := h.List(ctx); err != nil || entries == nil || len(entries) != 0 {
		t.Fatalf("fresh list: %v, %v", entries, err)
	}
	providerErr = nil
	item := map[string][]byte{"text/plain": []byte("secret")}
	if err := h.Add(ctx, item, time.Now()); err != nil {
		t.Fatal(err)
	}
	for _, want := range []error{ErrKeyringLocked, ErrKeyringUnavailable, ErrSecretKeyNotFound} {
		providerErr = want
		if _, err := h.List(ctx); !errors.Is(err, want) {
			t.Fatalf("list: got %v, want %v", err, want)
		}
		if err := h.Add(ctx, item, time.Now()); !errors.Is(err, want) {
			t.Fatalf("add: got %v, want %v", err, want)
		}
	}
	if !reflect.DeepEqual(calls, []bool{false, true, false, false, false, false, false, false}) {
		t.Fatalf("allowCreate calls: %v", calls)
	}
	if err := h.Close(); err != nil {
		t.Fatal(err)
	}
	h = openTestHistory(t, dir, func(ctx context.Context, create bool) ([]byte, error) {
		calls = append(calls, create)
		if providerErr != nil {
			return nil, providerErr
		}
		return historyTestKey(ctx, create)
	})
	if err := h.Add(ctx, item, time.Now()); !errors.Is(err, ErrSecretKeyNotFound) || calls[len(calls)-1] {
		t.Fatalf("reopened history tried to create replacement key: calls %v, error %v", calls, err)
	}
	providerErr = nil
	if entries, err := h.List(ctx); err != nil || len(entries) != 1 {
		t.Fatalf("unlocked list: %v, %v", entries, err)
	}
	path := filepath.Join(dir, historyIndex)
	if err := os.Remove(path); err != nil {
		t.Fatal(err)
	}
	if err := h.Add(ctx, item, time.Now()); err == nil || len(calls) != 10 {
		t.Fatalf("add after index disappeared: calls %v, error %v", calls, err)
	}
}

func TestHistoryWriteFailureKeepsIndex(t *testing.T) {
	if os.Geteuid() == 0 {
		t.Skip("root can write to a read-only directory")
	}
	ctx := context.Background()
	dir := filepath.Join(t.TempDir(), "history")
	h := openTestHistory(t, dir, historyTestKey)
	date := time.Now()
	if err := h.Add(ctx, map[string][]byte{"text/plain": []byte("original")}, date); err != nil {
		t.Fatal(err)
	}
	path := filepath.Join(dir, historyIndex)
	original, err := os.ReadFile(path)
	if err != nil {
		t.Fatal(err)
	}
	before, err := h.List(ctx)
	if err != nil || len(before) != 1 {
		t.Fatalf("list before write failure: %v, %v", before, err)
	}
	if err := os.Chmod(dir, 0500); err != nil {
		t.Fatal(err)
	}
	addErr := h.Add(ctx, map[string][]byte{"text/plain": []byte("new")}, date.Add(time.Second))
	deleteErr := h.Delete(ctx, before[0].ID)
	clearErr := h.Clear(ctx)
	if restore := os.Chmod(dir, 0700); restore != nil {
		t.Fatal(restore)
	}
	for _, err := range []error{addErr, deleteErr, clearErr} {
		if !errors.Is(err, os.ErrPermission) {
			t.Fatalf("mutation in read-only directory: %v", err)
		}
	}
	current, err := os.ReadFile(path)
	if err != nil || !bytes.Equal(original, current) {
		t.Fatalf("failed write changed index: %v", err)
	}
	entries, err := h.List(ctx)
	if err != nil || len(entries) != 1 || !entries[0].Date.Equal(date) {
		t.Fatalf("list after write failure: %v, %v", entries, err)
	}
	if got, err := h.Read(ctx, before[0].ID); err != nil || string(got["text/plain"]) != "original" {
		t.Fatalf("read after write failure: %v, %v", got, err)
	}
}

func TestHistoryConcurrencyAndLimits(t *testing.T) {
	ctx := context.Background()
	dir := filepath.Join(t.TempDir(), "history")
	h := openTestHistory(t, dir, historyTestKey)
	other, err := OpenHistory(filepath.Join(dir, "."), historyTestKey)
	if err == nil {
		other.Close()
		t.Fatal("opened a second writer")
	}
	oversized := map[string][]byte{"a": make([]byte, maxItem), "b": {1}}
	if err := h.Add(ctx, oversized, time.Now()); err == nil {
		t.Fatal("accepted an oversized item")
	}
	many := make(map[string][]byte)
	for i := 0; i <= maxFormats; i++ {
		many[fmt.Sprintf("text/x-%d", i)] = nil
	}
	if err := h.Add(ctx, many, time.Now()); err == nil {
		t.Fatal("accepted too many representations")
	}
	var wg sync.WaitGroup
	for i := 0; i < maxEntries+1; i++ {
		wg.Go(func() {
			date := time.Unix(int64(i), 0)
			if err := h.Add(ctx, map[string][]byte{"text/plain": {byte(i)}}, date); err != nil {
				t.Error(err)
			}
		})
	}
	wg.Wait()
	entries, err := h.List(ctx)
	if err != nil || len(entries) != maxEntries {
		t.Fatalf("bounded list: %d items, %v", len(entries), err)
	}
	evicted := entries[maxEntries-2].ID
	if err := h.Move(ctx, evicted, maxEntries); err != nil {
		t.Fatal(err)
	}
	if err := h.Add(ctx, map[string][]byte{"text/plain": {0}}, time.Unix(-1, 0)); err != nil {
		t.Fatal(err)
	}
	if _, err := h.Read(ctx, evicted); !errors.Is(err, os.ErrNotExist) {
		t.Fatalf("read evicted tail: %v", err)
	}
	files, err := os.ReadDir(dir)
	if err != nil || len(files) != maxEntries+1 {
		t.Fatalf("expected index and retained payloads, got %d files: %v", len(files), err)
	}
	entries = make([]Entry, maxHistory/maxItem+1)
	for i := range entries {
		entries[i].Formats = []Format{{Size: maxItem}}
	}
	if got := retainedEntries(entries); got != maxHistory/maxItem {
		t.Fatalf("byte budget retained %d entries", got)
	}
}

func TestHistoryMutations(t *testing.T) {
	ctx := context.Background()
	dir := filepath.Join(t.TempDir(), "history")
	keyErr := ErrSecretKeyNotFound
	var creates int
	key := func(ctx context.Context, create bool) ([]byte, error) {
		if create {
			creates++
			keyErr = nil
		}
		if keyErr != nil {
			return nil, keyErr
		}
		return historyTestKey(ctx, create)
	}
	h := openTestHistory(t, dir, key)
	if err := h.Clear(ctx); err != nil || creates != 0 {
		t.Fatalf("fresh clear: %v, creates=%d", err, creates)
	}
	if _, err := os.Stat(filepath.Join(dir, historyIndex)); !errors.Is(err, os.ErrNotExist) {
		t.Fatalf("fresh clear wrote an index: %v", err)
	}
	add := func(body string, seconds int64) {
		t.Helper()
		if err := h.Add(ctx, map[string][]byte{"text/plain": []byte(body)}, time.Unix(seconds, 0)); err != nil {
			t.Fatal(err)
		}
	}
	list := func() []Entry {
		t.Helper()
		entries, err := h.List(ctx)
		if err != nil {
			t.Fatal(err)
		}
		return entries
	}
	reopen := func() {
		t.Helper()
		if err := h.Close(); err != nil {
			t.Fatal(err)
		}
		h = openTestHistory(t, dir, func(ctx context.Context, create bool) ([]byte, error) {
			if create {
				t.Error("tried to create key for existing index")
			}
			return key(ctx, create)
		})
	}
	add("a", 100)
	add("b", 200)
	add("c", 300)
	before := list()
	if err := h.Move(ctx, before[2].ID, 1); err != nil {
		t.Fatal(err)
	}
	reopen()
	want := []Entry{before[2], before[0], before[1]}
	if got := list(); !reflect.DeepEqual(got, want) {
		t.Fatalf("moved and reopened: %v, want %v", got, want)
	}
	if err := h.Move(ctx, before[0].ID, 3); err != nil {
		t.Fatal(err)
	}
	add("d", 1)
	entries := list()
	want = []Entry{before[2], before[1], before[0]}
	if entries[0].Date.Unix() != 1 || !reflect.DeepEqual(entries[1:], want) {
		t.Fatalf("add changed manual order: %v", entries)
	}
	reopen()
	if got := list(); !reflect.DeepEqual(got, entries) {
		t.Fatalf("reopen changed manual order: %v", got)
	}
	for _, position := range []int{0, 5} {
		if err := h.Move(ctx, before[0].ID, position); !errors.Is(err, os.ErrInvalid) {
			t.Fatalf("move to %d: %v", position, err)
		}
	}
	if err := h.Move(ctx, before[0].ID, 4); err != nil {
		t.Fatalf("move to current position: %v", err)
	}
	if err := h.Delete(ctx, "../index"); !errors.Is(err, os.ErrInvalid) {
		t.Fatalf("delete invalid ID: %v", err)
	}
	keyErr = ErrKeyringLocked
	for _, err := range []error{h.Move(ctx, before[0].ID, 4), h.Delete(ctx, before[0].ID), h.Clear(ctx)} {
		if !errors.Is(err, ErrKeyringLocked) {
			t.Fatalf("locked mutation: %v", err)
		}
	}
	keyErr = nil
	if got := list(); !reflect.DeepEqual(got, entries) {
		t.Fatalf("locked mutation changed history: %v", got)
	}
	id := before[0].ID
	if err := h.Delete(ctx, id); err != nil {
		t.Fatal(err)
	}
	if _, err := os.Stat(filepath.Join(dir, payloadName(id))); !errors.Is(err, os.ErrNotExist) {
		t.Fatalf("deleted payload: %v", err)
	}
	reopen()
	if got := list(); !reflect.DeepEqual(got, entries[:3]) {
		t.Fatalf("reopen deleted history: %v", got)
	}
	for _, err := range []error{h.Move(ctx, id, 1), h.Delete(ctx, id)} {
		if !errors.Is(err, os.ErrNotExist) {
			t.Fatalf("mutation on missing ID: %v", err)
		}
	}
	if err := h.Clear(ctx); err != nil {
		t.Fatal(err)
	}
	files, err := os.ReadDir(dir)
	if err != nil || len(files) != 1 || files[0].Name() != historyIndex {
		t.Fatalf("clear left files: %v, %v", files, err)
	}
	reopen()
	if got := list(); len(got) != 0 {
		t.Fatalf("reopen cleared history: %v", got)
	}
	if err := h.Clear(ctx); err != nil {
		t.Fatalf("clear empty history: %v", err)
	}
	add("e", 0)
	if creates != 1 {
		t.Fatalf("expected to reuse the original key, creates=%d", creates)
	}
}

func TestHistoryDeleteReportsCleanupFailure(t *testing.T) {
	ctx := context.Background()
	dir := filepath.Join(t.TempDir(), "history")
	h := openTestHistory(t, dir, historyTestKey)
	if err := h.Add(ctx, map[string][]byte{"text/plain": {1}}, time.Now()); err != nil {
		t.Fatal(err)
	}
	entries, err := h.List(ctx)
	if err != nil || len(entries) != 1 {
		t.Fatalf("list: %v, %v", entries, err)
	}
	id := entries[0].ID
	path := filepath.Join(dir, payloadName(id))
	if err := os.Remove(path); err != nil {
		t.Fatal(err)
	}
	if err := os.Mkdir(path, 0700); err != nil {
		t.Fatal(err)
	}
	if err := os.WriteFile(filepath.Join(path, "block"), nil, 0600); err != nil {
		t.Fatal(err)
	}
	if err := h.Delete(ctx, id); err == nil {
		t.Fatal("delete did not report cleanup failure")
	}
	if got, err := h.List(ctx); err != nil || len(got) != 0 {
		t.Fatalf("delete did not commit logical removal: %v, %v", got, err)
	}
}
