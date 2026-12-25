// Adapted from github.com/gen2brain/pulse v0.1.0 (MIT). See LICENSE in this directory.
package pulse

import "context"

func (c *Client) setDeviceVolume(ctx context.Context, cmd uint32, name string, v CVolume) error {
	return c.ack(ctx, cmd, func(e *encoder) {
		e.u32(InvalidIndex)
		e.str(name)
		e.cvolume(v)
	})
}

func (c *Client) setDeviceFlag(ctx context.Context, cmd uint32, name string, on bool) error {
	return c.ack(ctx, cmd, func(e *encoder) {
		e.u32(InvalidIndex)
		e.str(name)
		e.boolean(on)
	})
}

// SetSinkVolume sets the volume of a sink.
func (c *Client) SetSinkVolume(ctx context.Context, sink string, v CVolume) error {
	return c.setDeviceVolume(ctx, cmdSetSinkVolume, sink, v)
}

// SetSourceVolume sets the volume of a source.
func (c *Client) SetSourceVolume(ctx context.Context, source string, v CVolume) error {
	return c.setDeviceVolume(ctx, cmdSetSourceVolume, source, v)
}

// SetSinkMute mutes or unmutes a sink.
func (c *Client) SetSinkMute(ctx context.Context, sink string, mute bool) error {
	return c.setDeviceFlag(ctx, cmdSetSinkMute, sink, mute)
}

// SetSourceMute mutes or unmutes a source.
func (c *Client) SetSourceMute(ctx context.Context, source string, mute bool) error {
	return c.setDeviceFlag(ctx, cmdSetSourceMute, source, mute)
}

// SuspendSink suspends or resumes a sink.
func (c *Client) SuspendSink(ctx context.Context, sink string, suspend bool) error {
	return c.setDeviceFlag(ctx, cmdSuspendSink, sink, suspend)
}

// SuspendSource suspends or resumes a source.
func (c *Client) SuspendSource(ctx context.Context, source string, suspend bool) error {
	return c.setDeviceFlag(ctx, cmdSuspendSource, source, suspend)
}

func (c *Client) setStreamVolume(ctx context.Context, cmd, index uint32, v CVolume) error {
	return c.ack(ctx, cmd, func(e *encoder) {
		e.u32(index)
		e.cvolume(v)
	})
}

func (c *Client) setStreamMute(ctx context.Context, cmd, index uint32, mute bool) error {
	return c.ack(ctx, cmd, func(e *encoder) {
		e.u32(index)
		e.boolean(mute)
	})
}

// SetSinkInputVolume sets the volume of a playback stream.
func (c *Client) SetSinkInputVolume(ctx context.Context, index uint32, v CVolume) error {
	return c.setStreamVolume(ctx, cmdSetSinkInputVolume, index, v)
}

// SetSourceOutputVolume sets the volume of a record stream.
func (c *Client) SetSourceOutputVolume(ctx context.Context, index uint32, v CVolume) error {
	if err := c.need(22); err != nil {
		return err
	}

	return c.setStreamVolume(ctx, cmdSetSourceOutputVolume, index, v)
}

// SetSinkInputMute mutes or unmutes a playback stream.
func (c *Client) SetSinkInputMute(ctx context.Context, index uint32, mute bool) error {
	return c.setStreamMute(ctx, cmdSetSinkInputMute, index, mute)
}

// SetSourceOutputMute mutes or unmutes a record stream.
func (c *Client) SetSourceOutputMute(ctx context.Context, index uint32, mute bool) error {
	if err := c.need(22); err != nil {
		return err
	}

	return c.setStreamMute(ctx, cmdSetSourceOutputMute, index, mute)
}

func (c *Client) move(ctx context.Context, cmd, index uint32, device string) error {
	return c.ack(ctx, cmd, func(e *encoder) {
		e.u32(index)
		e.u32(InvalidIndex)
		e.str(device)
	})
}

// MoveSinkInput moves a playback stream to another sink.
func (c *Client) MoveSinkInput(ctx context.Context, index uint32, sink string) error {
	return c.move(ctx, cmdMoveSinkInput, index, sink)
}

// MoveSourceOutput moves a record stream to another source.
func (c *Client) MoveSourceOutput(ctx context.Context, index uint32, source string) error {
	return c.move(ctx, cmdMoveSourceOutput, index, source)
}

// SetDefaultSink makes a sink the default.
func (c *Client) SetDefaultSink(ctx context.Context, sink string) error {
	return c.ack(ctx, cmdSetDefaultSink, func(e *encoder) { e.str(sink) })
}

// SetDefaultSource makes a source the default.
func (c *Client) SetDefaultSource(ctx context.Context, source string) error {
	return c.ack(ctx, cmdSetDefaultSource, func(e *encoder) { e.str(source) })
}

// SetCardProfile activates a card profile.
func (c *Client) SetCardProfile(ctx context.Context, card, profile string) error {
	if err := c.need(15); err != nil {
		return err
	}

	return c.ack(ctx, cmdSetCardProfile, func(e *encoder) {
		e.u32(InvalidIndex)
		e.str(card)
		e.str(profile)
	})
}

func (c *Client) setPort(ctx context.Context, cmd uint32, device, port string) error {
	if err := c.need(16); err != nil {
		return err
	}

	return c.ack(ctx, cmd, func(e *encoder) {
		e.u32(InvalidIndex)
		e.str(device)
		e.str(port)
	})
}

// SetSinkPort activates a sink port.
func (c *Client) SetSinkPort(ctx context.Context, sink, port string) error {
	return c.setPort(ctx, cmdSetSinkPort, sink, port)
}

// SetSourcePort activates a source port.
func (c *Client) SetSourcePort(ctx context.Context, source, port string) error {
	return c.setPort(ctx, cmdSetSourcePort, source, port)
}

// KillSinkInput removes a playback stream.
func (c *Client) KillSinkInput(ctx context.Context, index uint32) error {
	return c.ack(ctx, cmdKillSinkInput, func(e *encoder) { e.u32(index) })
}

// KillSourceOutput removes a record stream.
func (c *Client) KillSourceOutput(ctx context.Context, index uint32) error {
	return c.ack(ctx, cmdKillSourceOutput, func(e *encoder) { e.u32(index) })
}

func (c *Client) need(version int) error {
	if c.version < version {
		return ErrNotSupported
	}

	return nil
}
