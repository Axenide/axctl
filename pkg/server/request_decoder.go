package server

import (
	"encoding/json"
	"errors"
	"io"
)

const maxRequestBytes = 24 << 20

var errRequestTooLarge = errors.New("IPC request is too large")

type requestReader struct {
	source io.Reader
	offset int64
	end    int64
}

func (r *requestReader) Read(p []byte) (int, error) {
	remaining := r.end - r.offset
	if remaining <= 0 {
		return 0, errRequestTooLarge
	}
	if int64(len(p)) > remaining {
		p = p[:remaining]
	}
	n, err := r.source.Read(p)
	r.offset += int64(n)
	return n, err
}

type requestDecoder struct {
	reader  *requestReader
	decoder *json.Decoder
	limit   int64
}

func newRequestDecoder(source io.Reader, limit int64) requestDecoder {
	reader := &requestReader{source: source}
	return requestDecoder{reader: reader, decoder: json.NewDecoder(reader), limit: limit}
}

func (d requestDecoder) Decode(value any) error {
	d.reader.end = d.decoder.InputOffset() + d.limit
	return d.decoder.Decode(value)
}
