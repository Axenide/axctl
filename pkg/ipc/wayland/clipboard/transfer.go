package clipboard

import (
	"context"
	"io"
	"os"
	"time"

	"golang.org/x/sys/unix"
)

func (m *Manager) capture(ctx context.Context, cancel context.CancelFunc, generation uint64, offerID uint32, mimes []string) {
	defer cancel()
	formats := make(map[string][]byte, len(mimes))
	budget := MaxBytes
	for _, mime := range mimes {
		payload, err := m.receive(ctx, generation, offerID, mime, budget)
		if err != nil {
			return
		}
		formats[mime] = payload
		budget -= len(payload)
	}
	if !m.syncCapture(ctx, generation) {
		return
	}
	m.mu.Lock()
	if ctx.Err() != nil || generation != m.generation || m.publish(ctx, formats) != nil {
		m.mu.Unlock()
		return
	}
	m.mu.Unlock()
	if m.onCopy != nil {
		m.onCopy(clone(formats))
	}
}

func (m *Manager) syncCapture(ctx context.Context, generation uint64) bool {
	m.mu.Lock()
	if ctx.Err() != nil || generation != m.generation {
		m.mu.Unlock()
		return false
	}
	id := m.alloc()
	done := make(chan struct{})
	err := m.send(ctx, 1, 0, words(id), -1)
	if err == nil {
		m.syncs[id] = done
	}
	m.mu.Unlock()
	if err != nil {
		return false
	}
	select {
	case <-done:
		return true
	case <-ctx.Done():
		return false
	}
}

func (m *Manager) receive(ctx context.Context, generation uint64, offerID uint32, mime string, budget int) ([]byte, error) {
	read, write, err := os.Pipe()
	if err != nil {
		return nil, err
	}
	defer read.Close()
	deadline, _ := ctx.Deadline()
	if err := read.SetReadDeadline(deadline); err != nil {
		_ = write.Close()
		return nil, err
	}
	stop := context.AfterFunc(ctx, func() { _ = read.Close() })
	defer stop()
	m.mu.Lock()
	if generation != m.generation || ctx.Err() != nil {
		err = context.Canceled
	} else {
		err = m.send(ctx, offerID, 0, appendString(nil, mime), int(write.Fd()))
	}
	m.mu.Unlock()
	_ = write.Close()
	if err != nil {
		return nil, err
	}
	data, err := io.ReadAll(io.LimitReader(read, int64(budget)+1))
	if err != nil {
		return nil, err
	}
	if len(data) > budget {
		return nil, errProtocol
	}
	return data, nil
}

func (m *Manager) serve(fd int, payload []byte) {
	defer func() { <-m.outgoing }()
	if err := unix.SetNonblock(fd, true); err != nil {
		_ = unix.Close(fd)
		return
	}
	file := os.NewFile(uintptr(fd), "wayland-clipboard")
	defer file.Close()
	if err := file.SetWriteDeadline(time.Now().Add(transferTimeout)); err != nil {
		return
	}
	stop := context.AfterFunc(m.ctx, func() { _ = file.Close() })
	defer stop()
	_, _ = file.Write(payload)
}
