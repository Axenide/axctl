package niri

import (
	"encoding/json"
	"errors"
	"fmt"
	"net"
)

func (n *Niri) dial() (net.Conn, error) {
	return net.Dial("unix", n.socketPath)
}

func (n *Niri) writeRequest(conn net.Conn, req interface{}) error {
	enc := json.NewEncoder(conn)
	if err := enc.Encode(req); err != nil {
		return err
	}
	if conn, ok := conn.(*net.UnixConn); ok {
		_ = conn.CloseWrite()
	}
	return nil
}

type rawReply struct {
	Ok  json.RawMessage `json:"Ok"`
	Err json.RawMessage `json:"Err"`
}

func readReplyFromDecoder(dec *json.Decoder) (json.RawMessage, error) {
	var reply rawReply
	if err := dec.Decode(&reply); err != nil {
		return nil, err
	}
	if len(reply.Err) > 0 && string(reply.Err) != "null" {
		var msg string
		if uerr := json.Unmarshal(reply.Err, &msg); uerr == nil {
			return nil, fmt.Errorf("niri error: %s", msg)
		}
		return nil, fmt.Errorf("niri error: %s", string(reply.Err))
	}
	if len(reply.Ok) == 0 || string(reply.Ok) == "null" {
		return nil, nil
	}
	return reply.Ok, nil
}

func (n *Niri) readReply(conn net.Conn) (json.RawMessage, error) {
	return readReplyFromDecoder(json.NewDecoder(conn))
}

func (n *Niri) request(req interface{}, resp interface{}) error {
	n.mu.Lock()
	defer n.mu.Unlock()

	conn, err := n.dial()
	if err != nil {
		return err
	}
	defer conn.Close()

	if err := n.writeRequest(conn, req); err != nil {
		return err
	}

	ok, err := readReplyFromDecoder(json.NewDecoder(conn))
	if err != nil {
		return err
	}

	if resp == nil || len(ok) == 0 {
		return nil
	}
	if string(ok) == `"Handled"` {
		return nil
	}
	return json.Unmarshal(ok, resp)
}

func (n *Niri) requestRaw(req interface{}) (json.RawMessage, error) {
	n.mu.Lock()
	defer n.mu.Unlock()

	conn, err := n.dial()
	if err != nil {
		return nil, err
	}
	defer conn.Close()

	if err := n.writeRequest(conn, req); err != nil {
		return nil, err
	}
	return readReplyFromDecoder(json.NewDecoder(conn))
}

func unwrapVariant(ok json.RawMessage, variant string) (json.RawMessage, error) {
	if len(ok) == 0 {
		return nil, nil
	}
	if string(ok) == "null" {
		return nil, nil
	}
	var wrapped map[string]json.RawMessage
	if err := json.Unmarshal(ok, &wrapped); err != nil {
		return nil, err
	}
	return wrapped[variant], nil
}

func (n *Niri) requestAction(action interface{}) error {
	return n.request(map[string]interface{}{"Action": action}, nil)
}

func parseUint64ID(id string) (uint64, error) {
	var v uint64
	if id == "" {
		return 0, errors.New("empty id")
	}
	if _, err := fmt.Sscanf(id, "%d", &v); err != nil {
		return 0, fmt.Errorf("invalid id %q: %w", id, err)
	}
	return v, nil
}

func (n *Niri) windowIDField(id string) (map[string]interface{}, error) {
	if id == "" {
		return nil, nil
	}
	v, err := parseUint64ID(id)
	if err != nil {
		return nil, err
	}
	return map[string]interface{}{"id": v}, nil
}

func (n *Niri) workspaceReference(workspaceID string) (map[string]interface{}, error) {
	if workspaceID == "" {
		return nil, fmt.Errorf("workspace id required")
	}
	if v, err := parseUint64ID(workspaceID); err == nil {
		return map[string]interface{}{"reference": map[string]interface{}{"Id": v}}, nil
	}
	var idx int
	if _, err := fmt.Sscanf(workspaceID, "%d", &idx); err == nil {
		if idx < 0 || idx > 255 {
			return nil, fmt.Errorf("workspace index out of range: %d", idx)
		}
		return map[string]interface{}{"reference": map[string]interface{}{"Index": idx}}, nil
	}
	return map[string]interface{}{"reference": map[string]interface{}{"Name": workspaceID}}, nil
}
