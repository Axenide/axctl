package server

import (
	"context"
	"encoding/json"
	"fmt"
	"reflect"
	"testing"
	"time"
)

func TestMediaReadBatchIsolatesPlayerTimeout(t *testing.T) {
	slowStarted := make(chan struct{})
	slowFinished := make(chan struct{})
	client := &fakeMediaClient{
		execute: func(ctx context.Context, player, action string, value *string, key string) (any, error) {
			if player == "slow" {
				close(slowStarted)
				<-ctx.Done()
				close(slowFinished)
				return nil, ctx.Err()
			}
			select {
			case <-slowStarted:
			case <-ctx.Done():
				return nil, ctx.Err()
			}
			select {
			case <-slowFinished:
				return nil, fmt.Errorf("fast player was blocked behind slow player")
			default:
				return "Playing", nil
			}
		},
	}
	s := &Server{media: client}
	got := s.readMediaBatch(t.Context(), []string{"slow", "fast"}, "Status", "", 300*time.Millisecond)
	want := []mediaPlayerResult{
		{Player: "slow", Error: context.DeadlineExceeded.Error()},
		{Player: "fast", Result: "Playing"},
	}
	if !reflect.DeepEqual(got, want) {
		t.Fatalf("batch = %#v; want %#v", got, want)
	}
}

func TestMediaReadBatchLimitAndCancellation(t *testing.T) {
	const limit = 8
	ctx, cancel := context.WithCancel(t.Context())
	defer cancel()
	players := make([]string, limit*2)
	for i := range players {
		players[i] = fmt.Sprintf("demo.instance%d", i)
	}
	started := make(chan string, len(players))
	client := &fakeMediaClient{
		players: players,
		execute: func(ctx context.Context, player, action string, value *string, key string) (any, error) {
			started <- player
			<-ctx.Done()
			return nil, ctx.Err()
		},
	}
	s := &Server{media: client, servicesCtx: ctx}
	finished := make(chan []mediaPlayerResult, 1)
	go func() {
		result, _ := s.handleMedia("Volume", json.RawMessage(`{"all":true}`))
		results, _ := result.([]mediaPlayerResult)
		finished <- results
	}()
	timer := time.NewTimer(time.Second)
	defer timer.Stop()
	for range limit {
		select {
		case <-started:
		case <-timer.C:
			t.Fatal("too few players started concurrently")
		}
	}
	select {
	case player := <-started:
		t.Fatalf("player %q exceeded the batch concurrency limit", player)
	case <-time.After(40 * time.Millisecond):
	}
	cancel()
	select {
	case got := <-finished:
		want := make([]mediaPlayerResult, len(players))
		for i, player := range players {
			want[i] = mediaPlayerResult{Player: player, Error: context.Canceled.Error()}
		}
		if !reflect.DeepEqual(got, want) {
			t.Fatalf("canceled batch = %#v; want %#v", got, want)
		}
	case <-time.After(time.Second):
		t.Fatal("batch did not stop after cancellation")
	}
	select {
	case player := <-started:
		t.Fatalf("player %q started despite cancellation", player)
	default:
	}
}

func TestMediaMutationBatchRemainsSerial(t *testing.T) {
	players := []string{"demo", "demo.instance1"}
	started := make(chan string, len(players))
	release := make(chan struct{})
	ctx, cancel := context.WithCancel(t.Context())
	defer cancel()
	client := &fakeMediaClient{
		players: players,
		execute: func(ctx context.Context, player, action string, value *string, key string) (any, error) {
			started <- player
			if player == players[0] {
				select {
				case <-release:
				case <-ctx.Done():
					return nil, ctx.Err()
				}
			}
			return true, nil
		},
	}
	s := &Server{media: client, servicesCtx: ctx}
	finished := make(chan []mediaPlayerResult, 1)
	go func() {
		result, _ := s.handleMedia("Volume", json.RawMessage(`{"all":true,"value":"0.1+"}`))
		results, _ := result.([]mediaPlayerResult)
		finished <- results
	}()
	select {
	case first := <-started:
		if first != players[0] {
			t.Fatalf("first mutation ran on %q; want %q", first, players[0])
		}
	case <-time.After(time.Second):
		t.Fatal("first mutation did not start")
	}
	select {
	case player := <-started:
		t.Fatalf("mutation on %q overlapped the first mutation", player)
	case <-time.After(40 * time.Millisecond):
	}
	close(release)
	select {
	case got := <-finished:
		want := []mediaPlayerResult{{Player: players[0], Result: true}, {Player: players[1], Result: true}}
		if !reflect.DeepEqual(got, want) {
			t.Fatalf("mutation batch = %#v; want %#v", got, want)
		}
	case <-time.After(time.Second):
		t.Fatal("mutation batch did not finish")
	}
}
