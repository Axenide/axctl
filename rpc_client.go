package main

import (
	"encoding/json"
	"errors"
	"fmt"
	"net"

	"axctl/pkg/transport"
)

var (
	errRPCDial   = errors.New("connecting to daemon")
	errRPCVerify = errors.New("verifying daemon identity")
	errRPCSend   = errors.New("sending request")
	errRPCRead   = errors.New("reading response")
)

type daemonResponse struct {
	Result json.RawMessage `json:"result"`
	Error  string          `json:"error"`
}

// dialDaemon opens the daemon socket, optionally verifying the peer (only
// the clipboard CLI historically verified; the others preserve their
// no-verify behavior).
func dialDaemon(verifyPeer bool) (net.Conn, error) {
	conn, err := net.Dial("unix", transport.DefaultSocketPath())
	if err != nil {
		return nil, fmt.Errorf("%w: %v", errRPCDial, err)
	}
	if verifyPeer {
		if err := transport.VerifyPeerUID(conn); err != nil {
			conn.Close()
			return nil, fmt.Errorf("%w: %v", errRPCVerify, err)
		}
	}
	return conn, nil
}

// rpcCall performs one request/response round-trip with the daemon.
func rpcCall(method string, params any, verifyPeer bool) (daemonResponse, error) {
	conn, err := dialDaemon(verifyPeer)
	if err != nil {
		return daemonResponse{}, err
	}
	defer conn.Close()
	req := map[string]any{"id": 1, "method": method, "params": params}
	if err := json.NewEncoder(conn).Encode(req); err != nil {
		return daemonResponse{}, fmt.Errorf("%w: %v", errRPCSend, err)
	}
	var resp daemonResponse
	if err := json.NewDecoder(conn).Decode(&resp); err != nil {
		return daemonResponse{}, fmt.Errorf("%w: %v", errRPCRead, err)
	}
	return resp, nil
}
