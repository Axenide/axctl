package clipboard

import (
	"context"
	"crypto/aes"
	"crypto/cipher"
	"crypto/rand"
	"crypto/sha256"
	"encoding/hex"
	"encoding/json"
	"errors"
	"fmt"
	"io"
	"os"
	"sort"
	"strings"
	"sync"
	"time"
	"unicode/utf8"

	"golang.org/x/sys/unix"
)

const (
	historyIndex = "index"
	maxEntries   = 100
	maxHistory   = 128 << 20
	maxItem      = 16 << 20
	maxFormats   = 16
	maxMIME      = 1024
	maxIndex     = 12 << 20
)

type KeyProvider func(ctx context.Context, allowCreate bool) ([]byte, error)

type Entry struct {
	ID      string    `json:"id"`
	Date    time.Time `json:"date"`
	Formats []Format  `json:"formats"`
}

type Format struct {
	MIMEType string `json:"mimeType"`
	Size     int    `json:"size"`
	Checksum string `json:"checksum"`
}

type History struct {
	mu      sync.Mutex
	root    *os.Root
	dir     *os.File
	key     KeyProvider
	seen    bool
	index   os.FileInfo
	keyTag  [sha256.Size]byte
	entries []Entry
}

func OpenHistory(dir string, key KeyProvider) (*History, error) {
	if key == nil {
		return nil, errors.New("clipboard history requires a key provider")
	}
	if err := os.MkdirAll(dir, 0700); err != nil {
		return nil, err
	}
	root, err := os.OpenRoot(dir)
	if err != nil {
		return nil, err
	}
	lock, err := root.Open(".")
	if err != nil {
		root.Close()
		return nil, err
	}
	h := &History{dir: lock, root: root, key: key}
	info, err := lock.Stat()
	if err == nil && info.Mode().Perm()&0077 != 0 {
		err = errors.New("clipboard history directory is not private")
	}
	if err == nil {
		err = unix.Flock(int(lock.Fd()), unix.LOCK_EX|unix.LOCK_NB)
	}
	if err != nil {
		h.Close()
		return nil, fmt.Errorf("open clipboard history: %w", err)
	}
	return h, nil
}

func (h *History) Close() error {
	h.mu.Lock()
	defer h.mu.Unlock()
	if h.dir == nil {
		return nil
	}
	h.clearIndex()
	err := errors.Join(h.root.Close(), h.dir.Close())
	h.dir, h.root, h.key = nil, nil, nil
	return err
}

func (h *History) List(ctx context.Context) ([]Entry, error) {
	h.mu.Lock()
	defer h.mu.Unlock()
	if _, err := h.unlock(ctx, false); err != nil {
		return nil, err
	}
	out := make([]Entry, len(h.entries))
	copy(out, h.entries)
	for i := range out {
		out[i].Formats = append([]Format(nil), out[i].Formats...)
	}
	return out, nil
}

func (h *History) Read(ctx context.Context, id string) (map[string][]byte, error) {
	h.mu.Lock()
	defer h.mu.Unlock()
	aead, err := h.unlock(ctx, false)
	if err != nil {
		return nil, err
	}
	if !validHex(id, 16) {
		return nil, errors.New("invalid clipboard history ID")
	}
	for _, entry := range h.entries {
		if entry.ID != id {
			continue
		}
		size := itemSize(entry)
		data, err := h.readEncrypted(aead, payloadName(id), size)
		if err != nil {
			return nil, err
		}
		if len(data) != size {
			return nil, errors.New("invalid clipboard history payload size")
		}
		out := make(map[string][]byte, len(entry.Formats))
		for _, format := range entry.Formats {
			body := data[:format.Size:format.Size]
			if checksum(body) != format.Checksum {
				return nil, errors.New("clipboard history payload checksum mismatch")
			}
			out[format.MIMEType] = body
			data = data[format.Size:]
		}
		return out, nil
	}
	return nil, fmt.Errorf("clipboard history entry %s: %w", id, os.ErrNotExist)
}

func (h *History) Add(ctx context.Context, formats map[string][]byte, date time.Time) error {
	h.mu.Lock()
	defer h.mu.Unlock()
	if len(formats) == 0 || len(formats) > maxFormats {
		return errors.New("invalid number of clipboard representations")
	}
	entry := Entry{Date: date.UTC(), Formats: make([]Format, 0, len(formats))}
	size := 0
	for mime, data := range formats {
		if !validMIME(mime) || len(data) > maxItem-size {
			return errors.New("invalid or oversized clipboard representation")
		}
		size += len(data)
		entry.Formats = append(entry.Formats, Format{MIMEType: mime, Size: len(data), Checksum: checksum(data)})
	}
	var id [16]byte
	rand.Read(id[:])
	entry.ID = hex.EncodeToString(id[:])
	sort.Slice(entry.Formats, func(i, j int) bool { return entry.Formats[i].MIMEType < entry.Formats[j].MIMEType })
	aead, err := h.unlock(ctx, true)
	if err != nil {
		return err
	}
	next := make([]Entry, 0, len(h.entries)+1)
	next = append(next, entry)
	next = append(next, h.entries...)
	retained := retainedEntries(next)
	data := make([]byte, 0, size+aead.Overhead())
	for _, format := range entry.Formats {
		data = append(data, formats[format.MIMEType]...)
	}
	name := payloadName(entry.ID)
	if err := h.writeEncrypted(aead, name, data); err != nil {
		return err
	}
	if err := h.dir.Sync(); err != nil {
		h.root.Remove(name)
		return err
	}
	published, err := h.commitIndex(aead, next[:retained:retained])
	if err != nil {
		if !published {
			h.root.Remove(name)
		}
		return err
	}
	defer clear(next[retained:])
	return h.removePayloads(next[retained:])
}

func (h *History) Clear(ctx context.Context) error {
	h.mu.Lock()
	defer h.mu.Unlock()
	aead, err := h.unlock(ctx, false)
	if err != nil || len(h.entries) == 0 {
		return err
	}
	removed := h.entries
	if _, err := h.commitIndex(aead, []Entry{}); err != nil {
		return err
	}
	return h.removePayloads(removed)
}

func (h *History) Delete(ctx context.Context, id string) error {
	h.mu.Lock()
	defer h.mu.Unlock()
	aead, err := h.unlock(ctx, false)
	if err != nil {
		return err
	}
	i, err := h.entryIndex(id)
	if err != nil {
		return err
	}
	removed := h.entries[i : i+1]
	next := make([]Entry, 0, len(h.entries)-1)
	next = append(next, h.entries[:i]...)
	next = append(next, h.entries[i+1:]...)
	if _, err := h.commitIndex(aead, next); err != nil {
		return err
	}
	return h.removePayloads(removed)
}

func (h *History) Move(ctx context.Context, id string, position int) error {
	h.mu.Lock()
	defer h.mu.Unlock()
	aead, err := h.unlock(ctx, false)
	if err != nil {
		return err
	}
	i, err := h.entryIndex(id)
	if err != nil {
		return err
	}
	if position < 1 || position > len(h.entries) {
		return fmt.Errorf("clipboard history position out of range: %w", os.ErrInvalid)
	}
	target := position - 1
	if i == target {
		return nil
	}
	next := append([]Entry(nil), h.entries...)
	if i < target {
		copy(next[i:target], next[i+1:target+1])
	} else {
		copy(next[target+1:i+1], next[target:i])
	}
	next[target] = h.entries[i]
	_, err = h.commitIndex(aead, next)
	return err
}

func (h *History) entryIndex(id string) (int, error) {
	if !validHex(id, 16) {
		return -1, fmt.Errorf("invalid clipboard history ID: %w", os.ErrInvalid)
	}
	for i, entry := range h.entries {
		if entry.ID == id {
			return i, nil
		}
	}
	return -1, fmt.Errorf("clipboard history entry %s: %w", id, os.ErrNotExist)
}

func (h *History) commitIndex(aead cipher.AEAD, entries []Entry) (published bool, err error) {
	indexData, err := json.Marshal(entries)
	if err != nil {
		return false, err
	}
	if len(indexData) > maxIndex {
		return false, errors.New("clipboard history index is too large")
	}
	if err := h.writeEncrypted(aead, historyIndex, indexData); err != nil {
		return false, err
	}
	h.seen = true
	if err := h.dir.Sync(); err != nil {
		h.clearIndex()
		return true, fmt.Errorf("sync clipboard history index directory: %w", historyFileError(err))
	}
	h.entries = entries
	h.index, _ = h.root.Lstat(historyIndex)
	return true, nil
}

func (h *History) removePayloads(entries []Entry) error {
	var cleanupErr error
	removed := false
	for _, entry := range entries {
		err := h.root.Remove(payloadName(entry.ID))
		if err == nil {
			removed = true
		} else if !errors.Is(err, os.ErrNotExist) {
			cleanupErr = errors.Join(cleanupErr, historyFileError(err))
		}
	}
	if removed {
		cleanupErr = errors.Join(cleanupErr, historyFileError(h.dir.Sync()))
	}
	if cleanupErr != nil {
		return fmt.Errorf("clipboard history index updated but payload cleanup failed: %w", cleanupErr)
	}
	return nil
}

func historyFileError(err error) error {
	var pathErr *os.PathError
	if errors.As(err, &pathErr) {
		return pathErr.Err
	}
	return err
}

func (h *History) unlock(ctx context.Context, create bool) (_ cipher.AEAD, err error) {
	defer func() {
		if err != nil {
			h.clearIndex()
		}
	}()
	if h.root == nil {
		return nil, os.ErrClosed
	}
	if err := ctx.Err(); err != nil {
		return nil, err
	}
	info, err := h.root.Lstat(historyIndex)
	if err == nil {
		h.seen = true
	} else if !errors.Is(err, os.ErrNotExist) || h.seen {
		return nil, fmt.Errorf("stat clipboard history index: %w", err)
	}
	key, err := h.key(ctx, create && !h.seen)
	if err != nil {
		if !h.seen && !create && errors.Is(err, ErrSecretKeyNotFound) {
			h.clearIndex()
			return nil, nil
		}
		return nil, fmt.Errorf("unlock clipboard history: %w", err)
	}
	if len(key) != 32 {
		return nil, errors.New("invalid clipboard history key size")
	}
	block, err := aes.NewCipher(key)
	if err != nil {
		return nil, err
	}
	aead, err := cipher.NewGCMWithRandomNonce(block)
	if err != nil {
		return nil, err
	}
	tag := sha256.Sum256(key)
	if info == nil {
		h.clearIndex()
	} else if !privateFile(info) {
		return nil, errors.New("clipboard history index is not a private regular file")
	} else if h.index == nil || !os.SameFile(h.index, info) || h.index.ModTime() != info.ModTime() || h.index.Size() != info.Size() || h.keyTag != tag {
		data, err := h.readEncrypted(aead, historyIndex, maxIndex)
		if err != nil {
			return nil, err
		}
		var entries []Entry
		if err := json.Unmarshal(data, &entries); err != nil {
			return nil, fmt.Errorf("decode clipboard history index: %w", err)
		}
		if !validEntries(entries) {
			return nil, errors.New("invalid clipboard history index")
		}
		h.entries, h.index = entries, info
		h.removeOrphans()
	}
	h.keyTag = tag
	return aead, nil
}

func (h *History) clearIndex() {
	h.entries, h.index, h.keyTag = nil, nil, [sha256.Size]byte{}
}

func (h *History) removeOrphans() {
	dir, err := h.root.Open(".")
	if err != nil {
		return
	}
	defer dir.Close()
	names, err := dir.Readdirnames(-1)
	if err != nil || h.dir.Sync() != nil {
		return
	}
	live := make(map[string]bool, len(h.entries))
	for _, entry := range h.entries {
		live[payloadName(entry.ID)] = true
	}
	for _, name := range names {
		id, payload := strings.CutPrefix(name, "item-")
		tmpID, temp := strings.CutPrefix(name, ".tmp-")
		if (payload && validHex(id, 16) && !live[name]) || (temp && validHex(tmpID, 16)) {
			h.root.Remove(name)
		}
	}
}

func (h *History) readEncrypted(aead cipher.AEAD, name string, limit int) ([]byte, error) {
	info, err := h.root.Lstat(name)
	if err != nil {
		return nil, err
	}
	if !privateFile(info) {
		return nil, errors.New("clipboard history file is not a private regular file")
	}
	f, err := h.root.Open(name)
	if err != nil {
		return nil, err
	}
	defer f.Close()
	max := int64(limit + aead.Overhead())
	if info.Size() > max {
		return nil, errors.New("clipboard history ciphertext is too large")
	}
	data, err := io.ReadAll(io.LimitReader(f, max+1))
	if err != nil {
		return nil, err
	}
	if int64(len(data)) > max {
		return nil, errors.New("clipboard history ciphertext is too large")
	}
	data, err = aead.Open(data[:0], nil, data, historyAAD(name))
	if err != nil {
		return nil, fmt.Errorf("authenticate clipboard history %s: %w", name, err)
	}
	return data, nil
}

func (h *History) writeEncrypted(aead cipher.AEAD, name string, data []byte) error {
	var id [16]byte
	rand.Read(id[:])
	tmp := ".tmp-" + hex.EncodeToString(id[:])
	f, err := h.root.OpenFile(tmp, os.O_WRONLY|os.O_CREATE|os.O_EXCL, 0600)
	if err != nil {
		return err
	}
	defer h.root.Remove(tmp)
	_, err = f.Write(aead.Seal(data[:0], nil, data, historyAAD(name)))
	if err == nil {
		err = f.Sync()
	}
	if err = errors.Join(err, f.Close()); err != nil {
		return err
	}
	return h.root.Rename(tmp, name)
}

func privateFile(info os.FileInfo) bool {
	return info.Mode().IsRegular() && info.Mode().Perm()&0077 == 0
}

func payloadName(id string) string { return "item-" + id }

func historyAAD(name string) []byte { return []byte("axctl clipboard history v1:" + name) }

func checksum(data []byte) string {
	sum := sha256.Sum256(data)
	return hex.EncodeToString(sum[:])
}

func validHex(value string, size int) bool {
	if len(value) != size*2 {
		return false
	}
	for _, b := range []byte(value) {
		if !(b >= '0' && b <= '9' || b >= 'a' && b <= 'f') {
			return false
		}
	}
	return true
}

func validMIME(mime string) bool {
	return len(mime) > 0 && len(mime) <= maxMIME && utf8.ValidString(mime) && !strings.ContainsAny(mime, "\x00\r\n")
}

func itemSize(entry Entry) int {
	total := 0
	for _, format := range entry.Formats {
		total += format.Size
	}
	return total
}

func retainedEntries(entries []Entry) int {
	total := 0
	for i, entry := range entries {
		total += itemSize(entry)
		if i >= maxEntries || total > maxHistory {
			return i
		}
	}
	return len(entries)
}

func validEntries(entries []Entry) bool {
	if len(entries) > maxEntries {
		return false
	}
	ids := make(map[string]bool, len(entries))
	for _, entry := range entries {
		if !validHex(entry.ID, 16) || ids[entry.ID] || len(entry.Formats) == 0 || len(entry.Formats) > maxFormats {
			return false
		}
		ids[entry.ID] = true
		total := 0
		for j, format := range entry.Formats {
			if !validMIME(format.MIMEType) || !validHex(format.Checksum, sha256.Size) || format.Size < 0 || format.Size > maxItem-total {
				return false
			}
			if j > 0 && entry.Formats[j-1].MIMEType >= format.MIMEType {
				return false
			}
			total += format.Size
		}
	}
	return retainedEntries(entries) == len(entries)
}
