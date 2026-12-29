package main

import (
	"context"
	"encoding/json"
	"errors"
	"runtime"
	"sync/atomic"
	"time"

	"github.com/Microsoft/go-winio"
	"golang.org/x/sys/windows"
)

const stopDesktopEvent = "Local\\AmadeusGameMetrics.Desktop.Stop.v3"

var userDLL = windows.NewLazySystemDLL("user32.dll")

func sendDesktop(pkt desktopSample) {
	ctx, cancel := context.WithTimeout(context.Background(), 400*time.Millisecond)
	defer cancel()
	conn, err := winio.DialPipeAccess(ctx, desktopPipe, windows.FILE_GENERIC_READ|windows.FILE_WRITE_DATA)
	if err != nil {
		return
	}
	defer conn.Close()
	conn.SetDeadline(time.Now().Add(350 * time.Millisecond))
	if json.NewEncoder(conn).Encode(pkt) == nil {
		var ignored [1]byte
		conn.Read(ignored[:]) // wait for server close, no commands
	}
}

func stopDesktop() {
	event, err := windows.OpenEvent(windows.EVENT_MODIFY_STATE, false, utf(stopDesktopEvent))
	if err == nil {
		windows.SetEvent(event)
		windows.CloseHandle(event)
	}
}

// A slow display driver must not block the foreground or pipe heartbeat.
func desktopADLX(ctx context.Context, data *atomic.Pointer[sample], done chan<- struct{}) {
	defer close(done)
	runtime.LockOSThread()
	defer runtime.UnlockOSThread()
	var a adlxReader
	defer a.close()
	ticker := time.NewTicker(time.Second)
	defer ticker.Stop()
	for {
		v := values{}
		now := time.Now()
		a.sample(now, v)
		data.Store(&sample{now, v})
		select {
		case <-ctx.Done():
			return
		case <-ticker.C:
		}
	}
}

func desktop() {
	if windows.GetCurrentProcessToken().IsElevated() {
		return
	}
	event, err := windows.CreateEvent(nil, 1, 0, utf(stopDesktopEvent))
	if event != 0 {
		defer windows.CloseHandle(event)
	}
	if errors.Is(err, windows.ERROR_ALREADY_EXISTS) || err != nil {
		return
	}
	runtime.LockOSThread()
	defer runtime.UnlockOSThread()
	userDLL.NewProc("SetProcessDPIAware").Call()
	core, err := loadCore()
	if err != nil {
		return
	}
	var self overhead
	ctx, cancel := context.WithCancel(context.Background())
	var driver atomic.Pointer[sample]
	done := make(chan struct{})
	go desktopADLX(ctx, &driver, done)
	defer func() {
		cancel()
		select {
		case <-done:
		case <-time.After(2 * time.Second):
		}
	}()
	for {
		now := time.Now()
		packed, _, _ := core.focus.Call()
		pkt := desktopSample{PID: uint32(packed >> 16), Game: uint16(packed), Data: values{}}
		pkt.Data["adlx_state"] = 6
		if snapshot := driver.Load(); snapshot != nil && now.Sub(snapshot.time) <= 3*time.Second {
			for k, v := range snapshot.data {
				pkt.Data[k] = v
			}
		}
		self.process(windows.CurrentProcess(), "desktop", pkt.Data)
		sendDesktop(pkt)
		wait := max(100*time.Millisecond, time.Second-time.Since(now))
		if rc, _ := windows.WaitForSingleObject(event, uint32(wait/time.Millisecond)); rc != uint32(windows.WAIT_TIMEOUT) {
			return
		}
	}
}
