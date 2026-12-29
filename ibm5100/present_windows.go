package main

import (
	"context"
	"errors"
	"fmt"
	"io"
	"math"
	"os"
	"os/exec"
	"path/filepath"
	"sync"

	"time"
	"unsafe"

	"golang.org/x/sys/windows"
)

var errComponent = errors.New("missing or unexpected component")
var coreSHA string

type gameCore struct{ focus, begin, poll, value, end *windows.Proc }

// Load only the verified, installed DLL, once per process. Rust owns the process handle.
var loadCore = sync.OnceValues(func() (*gameCore, error) {
	self, err := os.Executable()
	if err != nil {
		return nil, err
	}
	file := filepath.Join(filepath.Dir(self), componentDir, coreDLL)
	if sum, err := fileHash(file); err != nil || fmt.Sprintf("%x", sum) != coreSHA {
		return nil, errComponent
	}
	dll, err := windows.LoadDLL(file)
	if err != nil {
		return nil, err
	}
	core := &gameCore{}
	for name, target := range map[string]**windows.Proc{"focus": &core.focus, "begin": &core.begin, "poll": &core.poll, "value": &core.value, "end": &core.end} {
		*target, err = dll.FindProc("collector_" + name)
		if err != nil {
			dll.Release()
			return nil, err
		}
	}
	return core, nil
})

type capture struct {
	core  *gameCore
	proc  windows.Handle
	usage overhead
}

func startWorker(cmd *exec.Cmd) (io.ReadCloser, windows.Handle, windows.Handle, error) {
	job, err := windows.CreateJobObject(nil, nil)
	if err != nil {
		return nil, 0, 0, err
	}
	var limits windows.JOBOBJECT_EXTENDED_LIMIT_INFORMATION
	limits.BasicLimitInformation.LimitFlags = windows.JOB_OBJECT_LIMIT_KILL_ON_JOB_CLOSE
	if _, err := windows.SetInformationJobObject(job, windows.JobObjectExtendedLimitInformation, uintptr(unsafe.Pointer(&limits)), uint32(unsafe.Sizeof(limits))); err != nil {
		windows.CloseHandle(job)
		return nil, 0, 0, err
	}
	pipe, err := cmd.StdoutPipe()
	if err != nil {
		windows.CloseHandle(job)
		return nil, 0, 0, err
	}
	if err = cmd.Start(); err != nil {
		pipe.Close()
		windows.CloseHandle(job)
		return nil, 0, 0, err
	}
	// This handle refers only to our child, never the game.
	handle, err := windows.OpenProcess(windows.PROCESS_QUERY_LIMITED_INFORMATION|windows.PROCESS_SET_QUOTA|windows.PROCESS_TERMINATE, false, uint32(cmd.Process.Pid))
	if err == nil {
		err = windows.AssignProcessToJobObject(job, handle)
	}
	if err != nil {
		cmd.Process.Kill()
		cmd.Wait()
		pipe.Close()
		if handle != 0 {
			windows.CloseHandle(handle)
		}
		windows.CloseHandle(job)
		return nil, 0, 0, err
	}
	return pipe, job, handle, nil
}

func openCapture(pid uint32) (*capture, error) {
	self, err := os.Executable()
	if err != nil {
		return nil, err
	}
	file := filepath.Join(filepath.Dir(self), componentDir, pmExe)
	if sum, err := fileHash(file); err != nil || fmt.Sprintf("%x", sum) != pmSHA {
		return nil, errComponent
	}
	core, err := loadCore()
	if err != nil {
		return nil, errComponent
	}
	handle, _, _ := core.begin.Call(uintptr(pid))
	if handle == 0 {
		return nil, errors.New("PresentMon start failed")
	}
	return &capture{core: core, proc: windows.Handle(handle)}, nil
}

func (c *capture) stop() { c.core.end.Call() }

func (c *capture) read(data values) bool {
	ok, _, _ := c.core.poll.Call()
	if ok == 0 {
		return false
	}
	c.usage.process(c.proc, "present", data)
	for i, key := range []string{"present_fps", "present_frame_time_ms", "present_low_fps", "present_frame_p99_ms"} {
		bits, _, _ := c.core.value.Call(uintptr(i))
		if n := math.Float64frombits(uint64(bits)); n > 0 && !math.IsInf(n, 0) {
			data[key] = n
		}
	}
	if data["present_fps"] > 0 {
		data["present_state"] = 2
	}
	return true
}

func collectFrames(ctx context.Context, c *cache, done chan<- struct{}) {
	defer close(done)
	var sources inputs
	go sources.listen(ctx, true)
	go sources.listen(ctx, false)
	var pm *capture
	defer func() {
		if pm != nil {
			pm.stop()
		}
	}()
	tick := time.NewTicker(time.Second)
	defer tick.Stop()
	var previous, previousSession uint32
	var previousGame uint16
	var last lastFrames
	var retry time.Time
	var failure float64
	for {
		now := time.Now()
		input := sources.read(now)
		pid, data := input.pid, input.data
		switched := pid != previous || input.session != previousSession || input.game != previousGame
		if switched {
			// A global driver reading at the focus boundary can still
			// belong to the previous foreground application.
			delete(data, "adlx_fps")
			retry = time.Time{}
			failure = 0
			if pm != nil {
				last.annotate(now, input)
				c.publish("frames", now, data)
				pm.stop()
				pm = nil
				// Stopping can take several seconds. Re-read the desktop
				// before the next publication, never mutate published data.
				previous, previousSession, previousGame = pid, input.session, input.game
				select {
				case <-ctx.Done():
					return
				case <-tick.C:
				}
				continue
			}
		}
		if pid != 0 {
			// A transient focus change must not start an ETW session.
			if pm == nil && !switched && !now.Before(retry) && ctx.Err() == nil {
				var err error
				pm, err = openCapture(pid)
				if err != nil {
					failure = 3
					if errors.Is(err, errComponent) {
						failure = 4
					}
					retry = now.Add(15 * time.Second)
				}
			}
			if pm != nil {
				if !pm.read(data) {
					pm.stop()
					pm = nil
					failure = 3
					data["present_state"] = failure
					retry = now.Add(15 * time.Second)
				}
			} else if failure != 0 {
				data["present_state"] = failure
			}
		}
		last.annotate(now, input)
		c.publish("frames", now, data)
		previous, previousSession, previousGame = pid, input.session, input.game
		select {
		case <-ctx.Done():
			return
		case <-tick.C:
		}
	}
}
