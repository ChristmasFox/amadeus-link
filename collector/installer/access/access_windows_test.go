package main

import (
	"errors"
	"fmt"
	"golang.org/x/sys/windows"
	"golang.org/x/sys/windows/registry"
	"golang.org/x/sys/windows/svc/mgr"
	"os"
	"path/filepath"
	"testing"
	"time"
)

func TestEnrollment(t *testing.T) {
	sid, err := windows.StringToSid(groupSID)
	if err != nil {
		t.Fatal(err)
	}
	if _, _, kind, err := sid.LookupAccount(""); err != nil || kind != windows.SidTypeAlias {
		t.Fatal("local group lookup", err)
	}
	for _, prior := range []bool{false, true} {
		sub := fmt.Sprintf("Software\\CollectorFixture%d", time.Now().UnixNano())
		key, _, err := registry.CreateKey(registry.CURRENT_USER, sub, registry.ALL_ACCESS)
		if err != nil {
			t.Fatal(err)
		}
		defer registry.DeleteKey(registry.CURRENT_USER, sub)
		defer key.Close()
		member := prior
		change := func(_ *windows.SID, add bool) (bool, error) {
			changed := member != add
			member = add
			return changed, nil
		}
		for i := 0; i < 2; i++ {
			if err := enroll(key, sid, change); err != nil || !member {
				t.Fatal(err)
			}
		}
		if err := withdraw(key, sid, change); err != nil || member != prior {
			t.Fatal("ownership", err)
		}
	}
}
func TestProtectedFiles(t *testing.T) {
	if !windows.GetCurrentProcessToken().IsElevated() {
		t.Skip("admin fixture only")
	}
	base, err := directory()
	if err != nil {
		t.Fatal(err)
	}
	dir := fmt.Sprintf("%s-test-%d", base, time.Now().UnixNano())
	if err = stage(dir); err != nil {
		t.Fatal(err)
	}
	defer os.RemoveAll(dir)
	if err = verify(dir); err != nil {
		t.Fatal(err)
	}
	if stage(dir) == nil {
		t.Fatal("reused unknown directory")
	}
	if err = os.WriteFile(filepath.Join(dir, "unexpected.dll"), []byte("test"), 0600); err != nil {
		t.Fatal(err)
	}
	if verify(dir) == nil {
		t.Fatal("accepted foreign file")
	}
}
func TestRegistration(t *testing.T) {
	if os.Getenv("GITHUB_ACTIONS") != "true" || os.Getenv("RUNNER_ENVIRONMENT") != "github-hosted" {
		t.Skip("hosted disposable VM only")
	}
	m, err := mgr.Connect()
	if err != nil {
		t.Fatal(err)
	}
	defer m.Disconnect()
	dir, err := directory()
	if err != nil {
		t.Fatal(err)
	}
	if _, err = os.Stat(dir); !os.IsNotExist(err) {
		t.Fatal("not empty")
	}
	if err = stage(dir); err != nil {
		t.Fatal(err)
	}
	defer os.RemoveAll(dir)
	// Only exercise service control metadata. Never start the service or install a driver.
	s, err := m.CreateService(service, filepath.Join(dir, worker), mgr.Config{ServiceStartName: "LocalSystem", StartType: mgr.StartAutomatic}, "--service")
	if err != nil {
		t.Fatal(err)
	}
	defer func() { s.Delete(); s.Close() }()
	other, err := matching(m, dir)
	if err != nil {
		t.Fatal(err)
	}
	other.Close()
	if _, err = matching(m, dir+"-other"); err == nil {
		t.Fatal("accepted wrong path")
	}
	if err = removeCPU(m, dir); err != nil {
		t.Fatal(err)
	}
	s.Close()
	if _, err = matching(m, dir); !errors.Is(err, windows.ERROR_SERVICE_DOES_NOT_EXIST) {
		t.Fatal(err)
	}
}
