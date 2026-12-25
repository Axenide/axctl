// Adapted from github.com/gen2brain/pulse v0.1.0 (MIT). See LICENSE in this directory.
package pulse

import "context"

// ServerInfo describes the server.
type ServerInfo struct {
	Name          string
	Version       string
	User          string
	Host          string
	SampleSpec    SampleSpec
	ChannelMap    ChannelMap
	DefaultSink   string
	DefaultSource string
	Cookie        uint32
}

// ServerInfo returns the server's name, version and defaults.
func (c *Client) ServerInfo(ctx context.Context) (*ServerInfo, error) {
	d, err := c.request(ctx, cmdGetServerInfo, nil)
	if err != nil {
		return nil, err
	}

	s := &ServerInfo{
		Name:          d.str(),
		Version:       d.str(),
		User:          d.optStr(),
		Host:          d.optStr(),
		SampleSpec:    d.sampleSpec(),
		DefaultSink:   d.optStr(),
		DefaultSource: d.optStr(),
		Cookie:        d.u32(),
	}

	if c.version >= 15 {
		s.ChannelMap = d.channelMap()
	}

	return s, d.finish()
}
