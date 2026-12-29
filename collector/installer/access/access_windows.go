package main

import (
	"bytes"
	"embed"
	"errors"
	"fmt"
	"os"
	"os/exec"
	"path/filepath"
	"runtime"
	"strings"
	"syscall"
	"time"
	"unsafe"

	"golang.org/x/sys/windows"
	"golang.org/x/sys/windows/registry"
	"golang.org/x/sys/windows/svc"
	"golang.org/x/sys/windows/svc/mgr"
)

// The elevated process only installs resources built into its own image.
//
//go:embed bundle/*
var assets embed.FS

const service = "AmadeusCollectorCpu"
const marker = `SOFTWARE\AmadeusCollectorCpu`
const worker = "AmadeusSensors.exe"
const driver = "PawnIO_setup.exe"
const groupSID = "S-1-5-32-559"
const caption = "Amadeus Collector · 温度与帧率权限"

func utf(s string) *uint16 { return windows.StringToUTF16Ptr(s) }
func message(text string, flags uint32) int32 {
	n, _ := windows.MessageBox(0, utf(text), utf(caption), flags)
	return n
}

type shellExecuteInfo struct {
	size, mask                    uint32
	hwnd                          windows.HWND
	verb, file, params, directory *uint16
	show                          int32
	instance, idlist, class, key  uintptr
	hotkey                        uint32
	icon                          uintptr
	process                       windows.Handle
}

func elevate(src, action string) (uint32, error) {
	runtime.LockOSThread()
	defer runtime.UnlockOSThread()
	if err := windows.CoInitializeEx(0, windows.COINIT_APARTMENTTHREADED); err == nil {
		defer windows.CoUninitialize()
	}
	info := shellExecuteInfo{mask: 0x40 | 0x100, verb: utf("runas"), file: utf(src), params: utf("--apply " + action), show: windows.SW_SHOWNORMAL}
	info.size = uint32(unsafe.Sizeof(info))
	ok, _, err := windows.NewLazySystemDLL("shell32.dll").NewProc("ShellExecuteExW").Call(uintptr(unsafe.Pointer(&info)))
	if ok == 0 {
		return 1, err
	}
	if info.process == 0 {
		return 1, errors.New("无法获取安装结果")
	}
	defer windows.CloseHandle(info.process)
	if _, err = windows.WaitForSingleObject(info.process, windows.INFINITE); err != nil {
		return 1, err
	}
	var result uint32
	err = windows.GetExitCodeProcess(info.process, &result)
	return result, err
}

// The desktop owner is independent of credentials supplied at the UAC prompt.
func desktopUser() (*windows.SID, error) {
	var pid uint32
	if _, err := windows.GetWindowThreadProcessId(windows.GetShellWindow(), &pid); err != nil || pid == 0 {
		return nil, errors.New("无法确认桌面用户")
	}
	proc, err := windows.OpenProcess(windows.PROCESS_QUERY_LIMITED_INFORMATION, false, pid)
	if err != nil {
		return nil, err
	}
	defer windows.CloseHandle(proc)
	var token windows.Token
	if err = windows.OpenProcessToken(proc, windows.TOKEN_QUERY, &token); err != nil {
		return nil, err
	}
	defer token.Close()
	user, err := token.GetTokenUser()
	if err != nil {
		return nil, err
	}
	return user.User.Sid, nil
}

func groupChange(user *windows.SID, add bool) (bool, error) {
	sid, err := windows.StringToSid(groupSID)
	if err != nil {
		return false, err
	}
	group, _, kind, err := sid.LookupAccount("")
	if err != nil || kind != windows.SidTypeAlias {
		return false, errors.New("找不到本机性能日志用户组")
	}
	method := "NetLocalGroupDelMembers"
	if add {
		method = "NetLocalGroupAddMembers"
	}
	rc, _, _ := windows.NewLazySystemDLL("netapi32.dll").NewProc(method).Call(0, uintptr(unsafe.Pointer(utf(group))), 0, uintptr(unsafe.Pointer(&user)), 1)
	switch syscall.Errno(rc) {
	case 0:
		return true, nil
	case windows.ERROR_MEMBER_IN_ALIAS:
		if add {
			return false, nil
		}
	case windows.ERROR_MEMBER_NOT_IN_ALIAS:
		if !add {
			return false, nil
		}
	}
	return false, syscall.Errno(rc)
}

func directory() (string, error) {
	base, err := windows.KnownFolderPath(windows.FOLDERID_ProgramFilesX64, 0)
	if err != nil {
		return "", err
	}
	if err = plain(base); err != nil {
		return "", err
	}
	return filepath.Join(base, service), nil
}
func plain(path string) error {
	attr, err := windows.GetFileAttributes(utf(path))
	if err != nil {
		return err
	}
	if attr&windows.FILE_ATTRIBUTE_REPARSE_POINT != 0 {
		return errors.New("组件路径含重定向")
	}
	return nil
}

// Only remove files belonging to this component. Never recurse into unknown directories.
func clean(dir string) error {
	if err := plain(dir); err != nil {
		if os.IsNotExist(err) {
			return nil
		}
		return err
	}
	entries, err := assets.ReadDir("bundle")
	if err != nil {
		return err
	}
	for _, f := range entries {
		if err = os.Remove(filepath.Join(dir, f.Name())); err != nil && !os.IsNotExist(err) {
			return err
		}
	}
	return os.Remove(dir)
}

func stage(dir string) (result error) {
	sd, err := windows.SecurityDescriptorFromString("O:BAD:P(A;OICI;FA;;;SY)(A;OICI;FA;;;BA)(A;OICI;GRGX;;;BU)")
	if err != nil {
		return err
	}
	sa := windows.SecurityAttributes{SecurityDescriptor: sd}
	sa.Length = uint32(unsafe.Sizeof(sa))
	if err = windows.CreateDirectory(utf(dir), &sa); err != nil {
		return err
	}
	defer func() {
		if result != nil {
			result = errors.Join(result, clean(dir))
		}
	}()
	entries, err := assets.ReadDir("bundle")
	if err != nil {
		return err
	}
	for _, e := range entries {
		data, err := assets.ReadFile("bundle/" + e.Name())
		if err != nil {
			return err
		}
		if err = os.WriteFile(filepath.Join(dir, e.Name()), data, 0644); err != nil {
			return err
		}
	}
	return nil
}
func verify(dir string) error {
	if err := plain(dir); err != nil {
		return err
	}
	files, err := os.ReadDir(dir)
	if err != nil {
		return err
	}
	expected, err := assets.ReadDir("bundle")
	if err != nil {
		return err
	}
	if len(files) != len(expected) {
		return errors.New("服务目录有变动，未覆盖。请先用原版卸载。")
	}
	for _, e := range files {
		path := filepath.Join(dir, e.Name())
		if !e.Type().IsRegular() || plain(path) != nil {
			return errors.New("组件路径异常")
		}
		a, err := assets.ReadFile("bundle/" + e.Name())
		if err != nil {
			return err
		}
		b, err := os.ReadFile(path)
		if err != nil || !bytes.Equal(a, b) {
			return errors.New("服务文件与安装包不一致，未执行")
		}
	}
	return nil
}

func hasDriver() bool {
	key, err := registry.OpenKey(registry.LOCAL_MACHINE, `SOFTWARE\Microsoft\Windows\CurrentVersion\Uninstall\PawnIO`, registry.QUERY_VALUE)
	if err != nil {
		return false
	}
	defer key.Close()
	v, _, _ := key.GetStringValue("DisplayVersion")
	return v != ""
}
func offerDriver(dir string) {
	if hasDriver() || message("未检测到 PawnIO。要打开官方驱动安装向导吗？安装驱动可能需要重启。可跳过，稍后再配置温度。", windows.MB_YESNO|windows.MB_DEFBUTTON2) != 6 {
		return
	}
	path := filepath.Join(dir, driver)
	trust := windows.WinTrustData{Size: uint32(unsafe.Sizeof(windows.WinTrustData{})), UIChoice: windows.WTD_UI_NONE, UnionChoice: windows.WTD_CHOICE_FILE, StateAction: windows.WTD_STATEACTION_VERIFY, FileOrCatalogOrBlobOrSgnrOrCert: unsafe.Pointer(&windows.WinTrustFileInfo{Size: uint32(unsafe.Sizeof(windows.WinTrustFileInfo{})), FilePath: utf(path)})}
	err := windows.WinVerifyTrustEx(windows.InvalidHWND, &windows.WINTRUST_ACTION_GENERIC_VERIFY_V2, &trust)
	trust.StateAction = windows.WTD_STATEACTION_CLOSE
	windows.WinVerifyTrustEx(windows.InvalidHWND, &windows.WINTRUST_ACTION_GENERIC_VERIFY_V2, &trust)
	if err != nil {
		message("驱动签名验证失败，已跳过。", windows.MB_ICONERROR)
		return
	}
	cmd := exec.Command(path)
	cmd.Dir = dir
	if cmd.Run() != nil || !hasDriver() {
		message("未确认 PawnIO 安装成功，仍可使用其他指标。", windows.MB_ICONWARNING)
	}
}

func matching(m *mgr.Mgr, dir string) (*mgr.Service, error) {
	s, err := m.OpenService(service)
	if err != nil {
		return nil, err
	}
	c, err := s.Config()
	if err != nil || !strings.EqualFold(c.BinaryPathName, syscall.EscapeArg(filepath.Join(dir, worker))+" --service") || !strings.EqualFold(c.ServiceStartName, "LocalSystem") || c.StartType != mgr.StartAutomatic {
		s.Close()
		return nil, errors.New("已有同名服务且配置不匹配，未修改")
	}
	return s, nil
}
func configureCPU(m *mgr.Mgr, dir string) error {
	s, err := matching(m, dir)
	if errors.Is(err, windows.ERROR_SERVICE_DOES_NOT_EXIST) {
		s, err = m.CreateService(service, filepath.Join(dir, worker), mgr.Config{DisplayName: "Amadeus Collector CPU", ServiceStartName: "LocalSystem", StartType: mgr.StartAutomatic, ErrorControl: mgr.ErrorNormal}, "--service")
	}
	if err != nil {
		return err
	}
	defer s.Close()
	if err = s.Start(); err != nil && !errors.Is(err, windows.ERROR_SERVICE_ALREADY_RUNNING) {
		return err
	}
	return nil
}
func removeCPU(m *mgr.Mgr, dir string) error {
	s, err := matching(m, dir)
	if errors.Is(err, windows.ERROR_SERVICE_DOES_NOT_EXIST) {
		return nil
	}
	if err != nil {
		return err
	}
	defer s.Close()
	if _, err = s.Control(svc.Stop); err != nil && !errors.Is(err, windows.ERROR_SERVICE_NOT_ACTIVE) {
		return err
	}
	for i := 0; i < 50; i++ {
		state, err := s.Query()
		if err != nil {
			return err
		}
		if state.State == svc.Stopped {
			return s.Delete()
		}
		time.Sleep(200 * time.Millisecond)
	}
	return errors.New("温度服务未能停止，请重试")
}

func enroll(key registry.Key, user *windows.SID, change func(*windows.SID, bool) (bool, error)) error {
	added, err := change(user, true)
	if err != nil || !added {
		return err
	}
	if err = key.SetDWordValue("Added", 1); err != nil {
		_, rollback := change(user, false)
		return errors.Join(err, rollback)
	}
	return nil
}

func withdraw(key registry.Key, user *windows.SID, change func(*windows.SID, bool) (bool, error)) error {
	added, _, err := key.GetIntegerValue("Added")
	if errors.Is(err, registry.ErrNotExist) {
		return nil
	}
	if err != nil {
		return err
	}
	if added == 1 {
		if _, err = change(user, false); err != nil {
			return err
		}
		return key.DeleteValue("Added")
	}
	return nil
}

func apply(user *windows.SID, action string) error {
	if !windows.GetCurrentProcessToken().IsElevated() {
		return errors.New("需要管理员确认")
	}
	dir, err := directory()
	if err != nil {
		return err
	}
	m, err := mgr.Connect()
	if err != nil {
		return err
	}
	defer m.Disconnect()
	key, err := registry.OpenKey(registry.LOCAL_MACHINE, marker, registry.ALL_ACCESS)
	if errors.Is(err, registry.ErrNotExist) {
		if action == "remove" {
			return nil
		}
		old, e := m.OpenService(service)
		if e == nil {
			old.Close()
			return errors.New("已存在其他同名服务，未修改")
		}
		if !errors.Is(e, windows.ERROR_SERVICE_DOES_NOT_EXIST) {
			return e
		}
		if err = stage(dir); err != nil {
			return err
		}
		k, exists, e := registry.CreateKey(registry.LOCAL_MACHINE, marker, registry.ALL_ACCESS)
		if e != nil || exists {
			if e == nil {
				k.Close()
			}
			return errors.Join(errors.New("无法登记温度组件"), clean(dir))
		}
		key = k
		if err = key.SetStringValue("Owner", user.String()); err != nil {
			key.Close()
			return errors.Join(err, registry.DeleteKey(registry.LOCAL_MACHINE, marker), clean(dir))
		}
	}
	if err != nil {
		return err
	}
	defer key.Close()
	owner, _, err := key.GetStringValue("Owner")
	if err != nil || owner != user.String() {
		return errors.New("温度服务由其他账户配置，请使用原账户操作")
	}
	if action == "remove" {
		if err = removeCPU(m, dir); err != nil {
			return err
		}
		if err = withdraw(key, user, groupChange); err != nil {
			return err
		}
		if err = clean(dir); err != nil {
			return err
		}
		return registry.DeleteKey(registry.LOCAL_MACHINE, marker)
	}
	if err = verify(dir); err != nil {
		return err
	}
	offerDriver(dir)
	a := enroll(key, user, groupChange)
	var b error
	if hasDriver() {
		b = configureCPU(m, dir)
	}
	if a != nil {
		a = fmt.Errorf("性能日志组配置失败：%w", a)
	}
	if b != nil {
		b = fmt.Errorf("温度服务配置失败：%w", b)
	}
	return errors.Join(a, b)
}

func report(src string) {
	group, _ := windows.StringToSid(groupSID)
	member, err := windows.Token(0).IsMember(group)
	fps := "请注销 Windows 后重新登录，再打开游戏验证帧率。"
	if err == nil && member {
		fps = "当前登录已具备性能日志组权限，请在游戏前台验证帧率。"
	}
	cpu := "未检测到 PawnIO，可稍后重试。"
	if hasDriver() {
		cmd := exec.Command(filepath.Join(filepath.Dir(src), "sensors", worker), "--probe-feed")
		cmd.SysProcAttr = &syscall.SysProcAttr{CreationFlags: windows.CREATE_NO_WINDOW}
		cpu = "暂未读到 CPU 温度，可稍后打开管理窗口查看。"
		if cmd.Run() == nil {
			cpu = "已读到 CPU 温度。"
		}
	}
	message(cpu+"\n\n"+fps, windows.MB_OK)
}

func authorize(src, action, owner string, ask func(string, string) (uint32, error)) error {
	code, err := ask(src, action+" "+owner)
	if err != nil {
		return err
	}
	if code != 0 {
		return errors.New("权限配置未全部完成，请检查上一步提示")
	}
	return nil
}

func run(args []string) error {
	if len(args) != 1 && len(args) != 3 {
		return errors.New("参数错误")
	}
	elevated := len(args) == 3
	action := args[0]
	if elevated {
		action = args[1]
	}
	if action != "configure" && action != "remove" {
		return errors.New("未知操作")
	}
	user, err := desktopUser()
	if err != nil {
		return err
	}
	if elevated {
		if args[0] != "--apply" || args[2] != user.String() {
			return errors.New("桌面账号不匹配")
		}
		return apply(user, action)
	}
	current, err := windows.GetCurrentProcessToken().GetTokenUser()
	if err != nil || current.User.Sid.String() != user.String() || windows.GetCurrentProcessToken().IsElevated() {
		return errors.New("请在游戏账号下普通双击运行，授权时再确认管理员身份")
	}
	src, err := os.Executable()
	if err != nil {
		return err
	}
	if action == "configure" {
		if message("是否配置 CPU 温度和帧率权限？\n\n将请求 Windows 管理员授权，安装只读温度服务，并把当前游戏账号加入性能日志用户组。该组可采集系统性能日志。缺少 PawnIO 时会另行询问。\n\n选择“否”继续普通采集，之后可从管理窗口配置。", windows.MB_YESNO|windows.MB_ICONINFORMATION) != 6 {
			return nil
		}
	} else {
		key, err := registry.OpenKey(registry.LOCAL_MACHINE, marker, registry.QUERY_VALUE)
		if errors.Is(err, registry.ErrNotExist) {
			return nil
		}
		if err != nil {
			return err
		}
		owner, _, err := key.GetStringValue("Owner")
		key.Close()
		if err != nil {
			return err
		}
		if owner != user.String() {
			return nil
		}
		if message("将移除本程序安装的温度服务，并撤销本程序新增的性能日志组成员资格。保留 PawnIO 和原有权限。是否继续？", windows.MB_YESNO) != 6 {
			return windows.ERROR_CANCELLED
		}
	}
	if err = authorize(src, action, user.String(), elevate); err != nil {
		return err
	}
	if action == "configure" {
		report(src)
	}
	return nil
}
func main() {
	if err := run(os.Args[1:]); err != nil {
		if !errors.Is(err, windows.ERROR_CANCELLED) {
			message(err.Error(), windows.MB_ICONWARNING)
		}
		os.Exit(1)
	}
}
