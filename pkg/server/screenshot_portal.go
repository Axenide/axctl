package server

import (
	"bytes"
	"fmt"
	"image"
	"io"
	"os"
	"os/exec"
	"path/filepath"
	"strings"
	"sync"
	"sync/atomic"
	"time"

	"github.com/godbus/dbus/v5"

	"axctl/pkg/screenshot"
)

const (
	portalDest            = "org.freedesktop.portal.Desktop"
	portalObjectPath      = "/org/freedesktop/portal/desktop"
	portalRequestIface    = "org.freedesktop.portal.Request"
	portalScreencastIface = "org.freedesktop.portal.ScreenCast"
	portalSessionIface    = "org.freedesktop.portal.Session"

	portalSourceMonitor = 1
	portalSourceWindow  = 2

	portalCreateTimeout = 10 * time.Second
	portalSelectTimeout = 5 * time.Minute
	portalStartTimeout  = 30 * time.Second
)

var portalTokenCounter atomic.Uint64

type portalClient struct {
	conn  *dbus.Conn
	sigCh chan *dbus.Signal
}

func connectPortalClient() (*portalClient, error) {
	conn, err := dbus.ConnectSessionBus()
	if err != nil {
		return nil, fmt.Errorf("session bus: %w", err)
	}
	client := &portalClient{conn: conn, sigCh: make(chan *dbus.Signal, 32)}
	conn.Signal(client.sigCh)
	if err := conn.AddMatchSignal(
		dbus.WithMatchSender(portalDest),
		dbus.WithMatchInterface(portalRequestIface),
		dbus.WithMatchMember("Response"),
	); err != nil {
		conn.Close()
		return nil, fmt.Errorf("portal signal match: %w", err)
	}
	return client, nil
}

func (c *portalClient) close() {
	_ = c.conn.Close()
}

func (c *portalClient) waitResponse(requestPath string, timeout time.Duration) (map[string]dbus.Variant, error) {
	deadline := time.NewTimer(timeout)
	defer deadline.Stop()
	for {
		select {
		case sig := <-c.sigCh:
			if string(sig.Path) != requestPath {
				continue
			}
			if len(sig.Body) < 2 {
				return nil, fmt.Errorf("portal response without results")
			}
			code, _ := sig.Body[0].(uint32)
			results, _ := sig.Body[1].(map[string]dbus.Variant)
			if code != 0 {
				return nil, fmt.Errorf("portal request failed (code %d): %v", code, results)
			}
			return results, nil
		case <-deadline.C:
			return nil, fmt.Errorf("timed out waiting for portal response")
		}
	}
}

func (c *portalClient) callWait(method string, timeout time.Duration, args ...interface{}) (map[string]dbus.Variant, error) {
	obj := c.conn.Object(portalDest, portalObjectPath)
	var handle dbus.ObjectPath
	call := obj.Call(portalScreencastIface+"."+method, 0, args...)
	if call.Err != nil {
		return nil, fmt.Errorf("portal %s: %w", method, call.Err)
	}
	if err := call.Store(&handle); err != nil {
		return nil, fmt.Errorf("portal %s handle: %w", method, err)
	}
	return c.waitResponse(string(handle), timeout)
}

func (c *portalClient) closeSession(sessionPath string) {
	obj := c.conn.Object(portalDest, dbus.ObjectPath(sessionPath))
	_ = obj.Call(portalSessionIface+".Close", 0).Err
}

func portalRestoreTokenPathFor(dataHome, home string) string {
	base := dataHome
	if base == "" {
		base = filepath.Join(home, ".local", "share")
	}
	return filepath.Join(base, "axctl", "portal-screencast-token")
}

func loadPortalRestoreToken() string {
	home, err := os.UserHomeDir()
	if err != nil {
		return ""
	}
	data, err := os.ReadFile(portalRestoreTokenPathFor(os.Getenv("XDG_DATA_HOME"), home))
	if err != nil {
		return ""
	}
	return strings.TrimSpace(string(data))
}

func savePortalRestoreToken(token string) error {
	if strings.TrimSpace(token) == "" {
		return nil
	}
	home, err := os.UserHomeDir()
	if err != nil {
		return err
	}
	path := portalRestoreTokenPathFor(os.Getenv("XDG_DATA_HOME"), home)
	if err := os.MkdirAll(filepath.Dir(path), 0o700); err != nil {
		return err
	}
	return os.WriteFile(path, []byte(token), 0o600)
}

func portalVariantInts(v dbus.Variant) ([]int, error) {
	val := v.Value()
	switch arr := val.(type) {
	case []dbus.Variant:
		out := make([]int, len(arr))
		for i, e := range arr {
			n, err := portalVariantInts(e)
			if err != nil || len(n) != 1 {
				return nil, fmt.Errorf("not an int list")
			}
			out[i] = n[0]
		}
		return out, nil
	case []interface{}:
		out := make([]int, len(arr))
		for i, e := range arr {
			switch n := e.(type) {
			case int32:
				out[i] = int(n)
			case uint32:
				out[i] = int(n)
			case int64:
				out[i] = int(n)
			case uint64:
				out[i] = int(n)
			case int:
				out[i] = n
			default:
				return nil, fmt.Errorf("unexpected element type %T", e)
			}
		}
		return out, nil
	case int32:
		return []int{int(arr)}, nil
	case uint32:
		return []int{int(arr)}, nil
	case int64:
		return []int{int(arr)}, nil
	case uint64:
		return []int{int(arr)}, nil
	case int:
		return []int{arr}, nil
	}
	return nil, fmt.Errorf("unexpected variant type %T", val)
}

type portalStreamInfo struct {
	nodeID    uint32
	width     int
	height    int
	transform int
	frameRate float64
}

func parsePortalStreams(v dbus.Variant) ([]portalStreamInfo, error) {
	val := v.Value()
	var elems []interface{}
	switch arr := val.(type) {
	case []dbus.Variant:
		for _, e := range arr {
			elems = append(elems, e.Value())
		}
	case []interface{}:
		elems = arr
	case [][]interface{}:
		for _, e := range arr {
			elems = append(elems, e)
		}
	default:
		return nil, fmt.Errorf("unexpected streams type %T", val)
	}
	var streams []portalStreamInfo
	for _, e := range elems {
		var pair []interface{}
		switch p := e.(type) {
		case []dbus.Variant:
			for _, x := range p {
				pair = append(pair, x.Value())
			}
		case []interface{}:
			pair = p
		default:
			continue
		}
		if len(pair) < 2 {
			continue
		}
		nodeID, _ := pair[0].(uint32)
		props, _ := pair[1].(map[string]dbus.Variant)
		info := portalStreamInfo{nodeID: nodeID}
		if sizeVar, ok := props["size"]; ok {
			if ints, err := portalVariantInts(sizeVar); err == nil && len(ints) == 2 {
				info.width, info.height = ints[0], ints[1]
			}
		}
		if trVar, ok := props["transform"]; ok {
			if ints, err := portalVariantInts(trVar); err == nil && len(ints) == 1 {
				info.transform = ints[0]
			}
		}
		if frVar, ok := props["frame_rate"]; ok {
			if fr, ok := frVar.Value().(float64); ok {
				info.frameRate = fr
			}
		}
		streams = append(streams, info)
	}
	return streams, nil
}

func portalGstArgs(nodeID uint32, width, height int) []string {
	return []string{
		"-q",
		"pipewiresrc", fmt.Sprintf("path=%d", nodeID), "do-timestamp=true", "!",
		"videoconvert", "!",
		fmt.Sprintf("video/x-raw,format=RGBA,width=%d,height=%d", width, height), "!",
		"fdsink", "fd=1",
	}
}

type lockedBuffer struct {
	mu  sync.Mutex
	buf bytes.Buffer
}

func (b *lockedBuffer) Write(p []byte) (int, error) {
	b.mu.Lock()
	defer b.mu.Unlock()
	return b.buf.Write(p)
}

func (b *lockedBuffer) String() string {
	b.mu.Lock()
	defer b.mu.Unlock()
	return b.buf.String()
}

type portalCapture struct {
	client      *portalClient
	sessionPath string
	nodeID      uint32
	width       int
	height      int

	cmd       *exec.Cmd
	stdout    io.ReadCloser
	stderr    *lockedBuffer
	stopCh    chan struct{}
	done      chan struct{}
	stopOnce  sync.Once
	mu        sync.Mutex
	err       error
	frameRate float64
}

func startPortalCapture(sourceTypes uint32) (*portalCapture, error) {
	client, err := connectPortalClient()
	if err != nil {
		return nil, err
	}
	pc := &portalCapture{client: client, stderr: &lockedBuffer{}, stopCh: make(chan struct{}), done: make(chan struct{})}
	fail := func(err error) (*portalCapture, error) {
		if pc.sessionPath != "" {
			client.closeSession(pc.sessionPath)
		}
		client.close()
		return nil, err
	}

	suffix := fmt.Sprintf("axctl_%d_%d", os.Getpid(), portalTokenCounter.Add(1))
	createResults, err := client.callWait("CreateSession", portalCreateTimeout, map[string]dbus.Variant{
		"handle_token":         dbus.MakeVariant(suffix),
		"session_handle_token": dbus.MakeVariant(suffix),
	})
	if err != nil {
		return fail(fmt.Errorf("portal create session: %w", err))
	}
	sessionVar, ok := createResults["session_handle"]
	if !ok {
		return fail(fmt.Errorf("portal create session: no session_handle in response"))
	}
	switch v := sessionVar.Value().(type) {
	case dbus.ObjectPath:
		pc.sessionPath = string(v)
	case string:
		pc.sessionPath = v
	}
	if pc.sessionPath == "" {
		return fail(fmt.Errorf("portal create session: empty session_handle (type %T)", sessionVar.Value()))
	}

	selectOptions := map[string]dbus.Variant{
		"types":    dbus.MakeVariant(sourceTypes),
		"multiple": dbus.MakeVariant(false),
	}
	if token := loadPortalRestoreToken(); token != "" {
		selectOptions["restore_token"] = dbus.MakeVariant(token)
	}
	selectResults, err := client.callWait("SelectSources", portalSelectTimeout,
		dbus.ObjectPath(pc.sessionPath), selectOptions)
	if err != nil {
		return fail(fmt.Errorf("portal select sources: %w", err))
	}
	if tokVar, ok := selectResults["restore_token"]; ok {
		if tok, ok := tokVar.Value().(string); ok {
			_ = savePortalRestoreToken(tok)
		}
	}

	startResults, err := client.callWait("Start", portalStartTimeout,
		dbus.ObjectPath(pc.sessionPath), "", map[string]dbus.Variant{})
	if err != nil {
		return fail(fmt.Errorf("portal start: %w", err))
	}
	if tokVar, ok := startResults["restore_token"]; ok {
		if tok, ok := tokVar.Value().(string); ok {
			_ = savePortalRestoreToken(tok)
		}
	}
	streamsVar, ok := startResults["streams"]
	if !ok {
		return fail(fmt.Errorf("portal start: no streams in response"))
	}
	streams, err := parsePortalStreams(streamsVar)
	if err != nil || len(streams) == 0 {
		return fail(fmt.Errorf("portal start: no usable streams (%v)", err))
	}
	stream := streams[0]
	pc.nodeID = stream.nodeID
	pc.frameRate = stream.frameRate
	pc.width, pc.height = stream.width, stream.height
	if stream.transform == 1 || stream.transform == 3 {
		pc.width, pc.height = pc.height, pc.width
	}
	if pc.width <= 0 || pc.height <= 0 {
		return fail(fmt.Errorf("portal start: stream reported size %dx%d", stream.width, stream.height))
	}
	return pc, nil
}

func (pc *portalCapture) startFrames(onFrame screenshot.FrameFunc, onError screenshot.ErrorFunc, minInterval time.Duration) (sessionStopper, error) {
	gstPath, err := exec.LookPath("gst-launch-1.0")
	if err != nil {
		return nil, fmt.Errorf("gst-launch-1.0 not found in PATH (required for portal source)")
	}
	cmd := exec.Command(gstPath, portalGstArgs(pc.nodeID, pc.width, pc.height)...)
	cmd.Stderr = pc.stderr
	stdout, err := cmd.StdoutPipe()
	if err != nil {
		return nil, fmt.Errorf("gst stdout pipe: %w", err)
	}
	if err := cmd.Start(); err != nil {
		return nil, fmt.Errorf("start gst-launch-1.0: %w", err)
	}
	pc.cmd = cmd
	pc.stdout = stdout
	go func() {
		err := pc.readLoop(onFrame, minInterval)
		pc.mu.Lock()
		pc.err = err
		pc.mu.Unlock()
		close(pc.done)
		if err != nil && onError != nil {
			onError(err)
		}
	}()
	return pc, nil
}

func (pc *portalCapture) stopping() bool {
	select {
	case <-pc.stopCh:
		return true
	default:
		return false
	}
}

func (pc *portalCapture) readLoop(onFrame screenshot.FrameFunc, minInterval time.Duration) error {
	frameSize := pc.width * pc.height * 4
	buf := make([]byte, frameSize)
	var last time.Time
	for {
		if _, err := io.ReadFull(pc.stdout, buf); err != nil {
			if pc.stopping() {
				return nil
			}
			tail := strings.TrimSpace(pc.stderr.String())
			if tail != "" {
				return fmt.Errorf("pipewire stream ended: %v (gst: %s)", err, tail)
			}
			return fmt.Errorf("pipewire stream ended: %w", err)
		}
		if pc.stopping() {
			return nil
		}
		if minInterval > 0 && !last.IsZero() {
			remaining := minInterval - time.Since(last)
			if remaining > 0 {
				select {
				case <-pc.stopCh:
					return nil
				case <-time.After(remaining):
				}
			}
		}
		img := &image.RGBA{Pix: buf, Stride: pc.width * 4, Rect: image.Rect(0, 0, pc.width, pc.height)}
		onFrame(screenshot.Frame{Image: img, Time: time.Now(), Source: "pipewire-portal"})
		last = time.Now()
	}
}

func (pc *portalCapture) Stop() error {
	pc.stopOnce.Do(func() {
		close(pc.stopCh)
		if pc.cmd != nil && pc.cmd.Process != nil {
			_ = pc.cmd.Process.Signal(os.Interrupt)
			select {
			case <-pc.done:
			case <-time.After(1 * time.Second):
			}
			_ = pc.cmd.Process.Kill()
			select {
			case <-pc.done:
			case <-time.After(3 * time.Second):
			}
			waitCh := make(chan struct{})
			go func() {
				_ = pc.cmd.Wait()
				close(waitCh)
			}()
			select {
			case <-waitCh:
			case <-time.After(5 * time.Second):
			}
		}
		if pc.sessionPath != "" {
			pc.client.closeSession(pc.sessionPath)
		}
		pc.client.close()
	})
	pc.mu.Lock()
	defer pc.mu.Unlock()
	return pc.err
}
