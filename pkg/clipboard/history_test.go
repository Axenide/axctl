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
	if err := os.Chmod(dir, 0500); err != nil {
		t.Fatal(err)
	}
	err = h.Add(ctx, map[string][]byte{"text/plain": []byte("new")}, date.Add(time.Second))
	if restore := os.Chmod(dir, 0700); restore != nil {
		t.Fatal(restore)
	}
	if !errors.Is(err, os.ErrPermission) {
		t.Fatalf("add to read-only directory: %v", err)
	}
	current, err := os.ReadFile(path)
	if err != nil || !bytes.Equal(original, current) {
		t.Fatalf("failed write changed index: %v", err)
	}
	entries, err := h.List(ctx)
	if err != nil || len(entries) != 1 || !entries[0].Date.Equal(date) {
		t.Fatalf("list after write failure: %v, %v", entries, err)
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
	if err != nil || len(entries) != maxEntries || entries[0].Date.Unix() != maxEntries || entries[maxEntries-1].Date.Unix() != 1 {
		t.Fatalf("bounded list: %d items, %v", len(entries), err)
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
