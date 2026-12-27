// Windows: Shell_NotifyIcon, toasts, DWM, the registry, WinHTTP and the system's cryptography.
#include "tu.h"
#include "wire.h"
#include <stdio.h>
#include <stdlib.h>
#include <string.h>
#include <wchar.h>
#include <windows.h>
#include <windowsx.h>
#include <shellscalingapi.h>
#include <shellapi.h>
#include <shlobj.h>
#include <dwmapi.h>
#include <wincrypt.h>
#include <bcrypt.h>
#include <winhttp.h>
#include <tlhelp32.h>
#include <roapi.h>
#include <winstring.h>
#include <windows.data.xml.dom.h>
#include <windows.ui.notifications.h>

#ifndef DWMWA_BORDER_COLOR
#define DWMWA_BORDER_COLOR 34
#define DWMWA_CAPTION_COLOR 35
#define DWMWA_TEXT_COLOR 36
#endif

#define TITLE L"Token Usage"
#define WINDOW_CLASS L"BloodUiWindowClass"
#define OLD_CLASS L"Zed::Window" // the Rust version of this app

static wchar_t *wide(const uint8_t *s, size_t len) {
    int n = len ? MultiByteToWideChar(CP_UTF8, 0, (const char *)s, (int)len, NULL, 0) : 0;
    wchar_t *out = calloc((size_t)n + 1, sizeof(wchar_t));
    if (out && n) MultiByteToWideChar(CP_UTF8, 0, (const char *)s, (int)len, out, n);
    return out;
}
static int64_t narrow(const wchar_t *s, uint8_t *out, size_t cap) {
    int len = (int)wcslen(s);
    if (!len) return 0;
    int n = WideCharToMultiByte(CP_UTF8, 0, s, len, NULL, 0, NULL, NULL);
    if (n <= 0 || (size_t)n > cap) return -1;
    return WideCharToMultiByte(CP_UTF8, 0, s, len, (char *)out, n, NULL, NULL);
}

// ---- the tray icon, on a thread of its own so a slow page never holds up its menu

#define WM_TRAY (WM_APP + 1)
#define WM_CHANGE (WM_APP + 2)
static HWND tray_window;
static HICON tray_icon;
static UINT taskbar_created;
static NOTIFYICONDATAW tray;

static HICON make_icon(const uint8_t *rgba, uint32_t size) {
    BITMAPV5HEADER header = {.bV5Size = sizeof header, .bV5Width = (LONG)size, .bV5Height = -(LONG)size,
                             .bV5Planes = 1, .bV5BitCount = 32, .bV5Compression = BI_BITFIELDS,
                             .bV5RedMask = 0x00ff0000, .bV5GreenMask = 0x0000ff00, .bV5BlueMask = 0xff,
                             .bV5AlphaMask = 0xff000000};
    uint8_t *bits = NULL;
    HDC dc = GetDC(NULL);
    HBITMAP color = CreateDIBSection(dc, (BITMAPINFO *)&header, DIB_RGB_COLORS, (void **)&bits, NULL, 0);
    ReleaseDC(NULL, dc);
    if (!color) return NULL;
    for (uint32_t i = 0; i < size * size; i++) {
        bits[i * 4] = rgba[i * 4 + 2];
        bits[i * 4 + 1] = rgba[i * 4 + 1];
        bits[i * 4 + 2] = rgba[i * 4];
        bits[i * 4 + 3] = rgba[i * 4 + 3];
    }
    HBITMAP mask = CreateBitmap((int)size, (int)size, 1, 1, NULL);
    ICONINFO info = {.fIcon = TRUE, .hbmMask = mask, .hbmColor = color};
    HICON icon = CreateIconIndirect(&info);
    DeleteObject(mask);
    DeleteObject(color);
    return icon;
}
static void tray_menu(HWND hwnd) {
    static const wchar_t *items[] = {L"Open Token Usage", L"Quick view", L"Refresh usage", NULL, L"Quit Token Usage"};
    HMENU menu = CreatePopupMenu();
    for (int i = 0, id = 0; i < 5; i++) {
        if (items[i]) AppendMenuW(menu, MF_STRING, (UINT_PTR)++id, items[i]);
        else AppendMenuW(menu, MF_SEPARATOR, 0, NULL);
    }
    POINT at;
    GetCursorPos(&at);
    // Without this the menu stays open after a click elsewhere.
    SetForegroundWindow(hwnd);
    int chosen = TrackPopupMenu(menu, TPM_RETURNCMD | TPM_NONOTIFY | TPM_RIGHTBUTTON, at.x, at.y, 0, hwnd, NULL);
    PostMessageW(hwnd, WM_NULL, 0, 0);
    DestroyMenu(menu);
    if (chosen > 0) tu_push(TU_MENU, chosen - 1, 0, 0, 0, NULL);
}
static LRESULT CALLBACK tray_proc(HWND hwnd, UINT message, WPARAM w, LPARAM l) {
    if (message == WM_TRAY) {
        if (LOWORD(l) == WM_LBUTTONUP) {
            NOTIFYICONIDENTIFIER id = {.cbSize = sizeof id, .hWnd = hwnd, .uID = 1};
            RECT r = {0};
            Shell_NotifyIconGetRect(&id, &r);
            // The click lets the quick view take the focus.
            AllowSetForegroundWindow(GetCurrentProcessId());
            tu_push(TU_TRAY_CLICK, r.left, r.top, r.right - r.left, r.bottom - r.top, NULL);
        } else if (LOWORD(l) == WM_RBUTTONUP) {
            tray_menu(hwnd);
        }
        return 0;
    }
    if (message == WM_CHANGE) {
        NOTIFYICONDATAW *next = (NOTIFYICONDATAW *)l;
        HICON old = tray_icon;
        tray.hIcon = tray_icon = next->hIcon;
        memcpy(tray.szTip, next->szTip, sizeof tray.szTip);
        free(next);
        Shell_NotifyIconW(NIM_MODIFY, &tray);
        if (old) DestroyIcon(old);
        return 0;
    }
    if (message == taskbar_created && taskbar_created) { // Explorer restarted
        Shell_NotifyIconW(NIM_ADD, &tray);
        return 0;
    }
    if (message == WM_CLOSE) {
        Shell_NotifyIconW(NIM_DELETE, &tray);
        DestroyWindow(hwnd);
        return 0;
    }
    if (message == WM_DESTROY) {
        PostQuitMessage(0);
        return 0;
    }
    return DefWindowProcW(hwnd, message, w, l);
}
static HANDLE tray_ready;
static DWORD WINAPI tray_thread(void *unused) {
    (void)unused;
    WNDCLASSW class = {.lpfnWndProc = tray_proc, .hInstance = GetModuleHandleW(NULL), .lpszClassName = L"TokenUsageTray"};
    RegisterClassW(&class);
    // Not a message-only window: those are not told that Explorer restarted.
    HWND hwnd = CreateWindowExW(WS_EX_TOOLWINDOW, class.lpszClassName, L"", WS_POPUP, 0, 0, 0, 0, NULL, NULL,
                                class.hInstance, NULL);
    taskbar_created = RegisterWindowMessageW(L"TaskbarCreated");
    tray = (NOTIFYICONDATAW){.cbSize = sizeof tray, .hWnd = hwnd, .uID = 1, .uFlags = NIF_ICON | NIF_TIP | NIF_MESSAGE,
                             .uCallbackMessage = WM_TRAY, .hIcon = tray_icon, .szTip = TITLE};
    bool added = hwnd && Shell_NotifyIconW(NIM_ADD, &tray);
    tray_window = added ? hwnd : NULL;
    SetEvent(tray_ready);
    if (!added) return 1;
    MSG message;
    while (GetMessageW(&message, NULL, 0, 0) > 0) {
        TranslateMessage(&message);
        DispatchMessageW(&message);
    }
    return 0;
}
uint64_t tu_tray_open(const uint8_t *rgba, size_t len, uint32_t size) {
    if (tray_window || len != (size_t)size * size * 4) return 0;
    tray_icon = make_icon(rgba, size);
    tray_ready = CreateEventW(NULL, TRUE, FALSE, NULL);
    HANDLE thread = CreateThread(NULL, 0, tray_thread, NULL, 0, NULL);
    if (!thread) return 0;
    WaitForSingleObject(tray_ready, 10000);
    CloseHandle(thread);
    return tray_window != NULL;
}
uint64_t tu_tray_show(const uint8_t *rgba, size_t len, uint32_t size, const uint8_t *tip, size_t tip_len) {
    if (!tray_window || len != (size_t)size * size * 4) return 0;
    NOTIFYICONDATAW *next = calloc(1, sizeof *next);
    wchar_t *text = wide(tip, tip_len);
    if (!next || !text) return 0;
    next->hIcon = make_icon(rgba, size);
    wcsncpy_s(next->szTip, ARRAYSIZE(next->szTip), text, _TRUNCATE);
    free(text);
    if (PostMessageW(tray_window, WM_CHANGE, 0, (LPARAM)next)) return 1;
    free(next);
    return 0;
}
void tu_tray_close(void) {
    if (tray_window) SendMessageTimeoutW(tray_window, WM_CLOSE, 0, 0, SMTO_ABORTIFHUNG, 1000, NULL);
    tray_window = NULL;
}

// ---- the registry

int64_t tu_reg_read(const uint8_t *key, size_t key_len, const uint8_t *name, size_t name_len, uint32_t kind,
                    uint8_t *out, size_t cap) {
    wchar_t *k = wide(key, key_len), *n = wide(name, name_len);
    uint8_t data[8192];
    DWORD size = sizeof data - 2;
    LSTATUS status = RegGetValueW(HKEY_CURRENT_USER, k, n,
                                  kind == REG_SZ ? RRF_RT_REG_SZ : kind == REG_DWORD ? RRF_RT_REG_DWORD : RRF_RT_REG_BINARY,
                                  NULL, data, &size);
    free(k);
    free(n);
    if (status != ERROR_SUCCESS) return -1;
    if (kind == REG_SZ) return narrow((wchar_t *)data, out, cap);
    if (size > cap) return -1;
    memcpy(out, data, size);
    return size;
}
int64_t tu_reg_write(const uint8_t *key, size_t key_len, const uint8_t *name, size_t name_len, uint32_t kind,
                     const uint8_t *value, size_t value_len) {
    wchar_t *k = wide(key, key_len), *n = wide(name, name_len);
    LSTATUS status;
    if (kind == REG_SZ) {
        wchar_t *v = wide(value, value_len);
        status = RegSetKeyValueW(HKEY_CURRENT_USER, k, n, REG_SZ, v, (DWORD)((wcslen(v) + 1) * 2));
        free(v);
    } else {
        status = RegSetKeyValueW(HKEY_CURRENT_USER, k, n, kind, value, (DWORD)value_len);
    }
    free(k);
    free(n);
    return status;
}
int64_t tu_reg_delete(const uint8_t *key, size_t key_len, const uint8_t *name, size_t name_len) {
    wchar_t *k = wide(key, key_len), *n = wide(name, name_len);
    LSTATUS status = RegDeleteKeyValueW(HKEY_CURRENT_USER, k, n);
    free(k);
    free(n);
    return status == ERROR_FILE_NOT_FOUND ? 0 : status;
}
uint64_t tu_light_taskbar(void) {
    DWORD value = 0, size = sizeof value;
    LSTATUS status = RegGetValueW(HKEY_CURRENT_USER, L"Software\\Microsoft\\Windows\\CurrentVersion\\Themes\\Personalize",
                                  L"SystemUsesLightTheme", RRF_RT_REG_DWORD, NULL, &value, &size);
    return status == ERROR_SUCCESS && value == 1;
}
int64_t tu_folder(uint32_t which, uint8_t *out, size_t cap) {
    if (which == 3) {
        wchar_t path[MAX_PATH];
        UINT n = GetSystemDirectoryW(path, MAX_PATH);
        return n && n < MAX_PATH ? narrow(path, out, cap) : -1;
    }
    const KNOWNFOLDERID *ids[] = {&FOLDERID_LocalAppData, &FOLDERID_RoamingAppData, &FOLDERID_Profile};
    if (which > 2) return -1;
    wchar_t *path = NULL;
    int64_t n = SUCCEEDED(SHGetKnownFolderPath(ids[which], 0, NULL, &path)) ? narrow(path, out, cap) : -1;
    CoTaskMemFree(path);
    return n;
}

// ---- the installed copy

int64_t tu_exe(uint8_t *out, size_t cap) {
    wchar_t path[4096];
    DWORD n = GetModuleFileNameW(NULL, path, 4096);
    return n && n < 4096 ? narrow(path, out, cap) : -1;
}
uint64_t tu_process_id(void) { return GetCurrentProcessId(); }
uint64_t tu_process_of(const uint8_t *exe, size_t exe_len) {
    wchar_t *want = wide(exe, exe_len), path[4096];
    const wchar_t *name = wcsrchr(want, L'\\');
    DWORD found = 0;
    HANDLE all = CreateToolhelp32Snapshot(TH32CS_SNAPPROCESS, 0);
    PROCESSENTRY32W entry = {.dwSize = sizeof entry};
    for (BOOL more = Process32FirstW(all, &entry); more && !found; more = Process32NextW(all, &entry)) {
        if (_wcsicmp(entry.szExeFile, name ? name + 1 : want)) continue;
        HANDLE process = OpenProcess(PROCESS_QUERY_LIMITED_INFORMATION, FALSE, entry.th32ProcessID);
        DWORD size = 4096;
        if (process && QueryFullProcessImageNameW(process, 0, path, &size) && !_wcsicmp(path, want)) found = entry.th32ProcessID;
        if (process) CloseHandle(process);
    }
    if (all != INVALID_HANDLE_VALUE) CloseHandle(all);
    free(want);
    return found;
}
// What the app saves is replaced in one step, so nothing is left half written.
uint64_t tu_stop(uint64_t process) {
    HANDLE handle = OpenProcess(PROCESS_TERMINATE, FALSE, (DWORD)process);
    bool stopped = handle && TerminateProcess(handle, 0);
    if (handle) CloseHandle(handle);
    return stopped;
}
uint64_t tu_locked(const uint8_t *path, size_t path_len) {
    wchar_t *p = wide(path, path_len);
    HANDLE file = CreateFileW(p, GENERIC_WRITE, FILE_SHARE_READ | FILE_SHARE_WRITE, NULL, OPEN_EXISTING, 0, NULL);
    bool locked = file == INVALID_HANDLE_VALUE && GetLastError() == ERROR_SHARING_VIOLATION;
    if (file != INVALID_HANDLE_VALUE) CloseHandle(file);
    free(p);
    return locked;
}
uint64_t tu_exe_version(const uint8_t *path, size_t path_len) {
    wchar_t *p = wide(path, path_len);
    DWORD size = GetFileVersionInfoSizeW(p, NULL);
    uint8_t *data = calloc(1, size + 1);
    VS_FIXEDFILEINFO *info = NULL;
    UINT len = 0;
    uint64_t version = 0;
    if (size && GetFileVersionInfoW(p, 0, size, data) && VerQueryValueW(data, L"\\", (void **)&info, &len) && len >= sizeof *info)
        version = (uint64_t)info->dwFileVersionMS << 16 | info->dwFileVersionLS >> 16;
    free(data);
    free(p);
    return version;
}
uint64_t tu_shortcut(const uint8_t *path, size_t path_len, const uint8_t *target, size_t target_len) {
    wchar_t *p = wide(path, path_len), *t = wide(target, target_len);
    for (wchar_t *c = p; *c; c++) if (*c == L'/') *c = L'\\';
    IShellLinkW *link = NULL;
    IPersistFile *file = NULL;
    HRESULT ready = CoInitializeEx(NULL, COINIT_APARTMENTTHREADED);
    HRESULT hr = CoCreateInstance(&CLSID_ShellLink, NULL, CLSCTX_INPROC_SERVER, &IID_IShellLinkW, (void **)&link);
    if (SUCCEEDED(hr)) {
        link->lpVtbl->SetPath(link, t);
        wchar_t *slash = wcsrchr(t, L'\\');
        if (slash) {
            *slash = 0;
            link->lpVtbl->SetWorkingDirectory(link, t);
        }
        if (SUCCEEDED(hr = link->lpVtbl->QueryInterface(link, &IID_IPersistFile, (void **)&file))) {
            hr = file->lpVtbl->Save(file, p, TRUE);
            file->lpVtbl->Release(file);
        }
        link->lpVtbl->Release(link);
    }
    if (SUCCEEDED(ready)) CoUninitialize();
    free(p);
    free(t);
    return SUCCEEDED(hr);
}
uint64_t tu_open_file(const uint8_t *path, size_t path_len) {
    wchar_t *p = wide(path, path_len);
    INT_PTR code = (INT_PTR)ShellExecuteW(NULL, L"open", p, NULL, NULL, SW_SHOWNORMAL);
    free(p);
    return code > 32;
}

// ---- the main window

typedef struct Find {
    bool own;
    HWND found;
} Find;
static BOOL CALLBACK find_one(HWND hwnd, LPARAM l) {
    Find *find = (Find *)l;
    wchar_t text[64];
    if (!GetWindowTextW(hwnd, text, 64) || wcscmp(text, TITLE)) return TRUE;
    wchar_t class[64] = L"";
    GetClassNameW(hwnd, class, 64);
    if (wcscmp(class, WINDOW_CLASS) && wcscmp(class, OLD_CLASS)) return TRUE;
    DWORD process = 0;
    GetWindowThreadProcessId(hwnd, &process);
    if ((process == GetCurrentProcessId()) != find->own) return TRUE;
    find->found = hwnd;
    return FALSE;
}
static HWND find_window(bool own) {
    Find find = {own, NULL};
    EnumWindows(find_one, (LPARAM)&find);
    return find.found;
}
static COLORREF colorref(uint32_t rgb) { return RGB(rgb >> 16 & 255, rgb >> 8 & 255, rgb & 255); }
uint64_t tu_title_bar(uint32_t background, uint32_t text, uint64_t dark) {
    HWND hwnd = find_window(true);
    if (!hwnd) return 0;
    BOOL mode = dark != 0;
    COLORREF back = colorref(background), front = colorref(text);
    DwmSetWindowAttribute(hwnd, DWMWA_USE_IMMERSIVE_DARK_MODE, &mode, sizeof mode);
    DwmSetWindowAttribute(hwnd, DWMWA_CAPTION_COLOR, &back, sizeof back);
    DwmSetWindowAttribute(hwnd, DWMWA_TEXT_COLOR, &front, sizeof front);
    DwmSetWindowAttribute(hwnd, DWMWA_BORDER_COLOR, &back, sizeof back);
    return 1;
}
static void bring_forward(HWND hwnd) {
    ShowWindow(hwnd, IsIconic(hwnd) ? SW_RESTORE : SW_SHOW);
    DWORD current = GetCurrentThreadId();
    DWORD front = GetWindowThreadProcessId(GetForegroundWindow(), NULL);
    DWORD target = GetWindowThreadProcessId(hwnd, NULL);
    bool a = front && front != current && AttachThreadInput(current, front, TRUE);
    bool b = target && target != current && target != front && AttachThreadInput(current, target, TRUE);
    SetForegroundWindow(hwnd);
    BringWindowToTop(hwnd);
    if (b) AttachThreadInput(current, target, FALSE);
    if (a) AttachThreadInput(current, front, FALSE);
}
uint64_t tu_present(void) {
    HWND hwnd = find_window(true);
    if (!hwnd) return 0;
    bring_forward(hwnd);
    return 1;
}
// The lock is taken before the window exists. A second launch waits: if the owner exits first, it
// takes the lock over and opens the window instead of leaving none. Kept until the process ends.
uint64_t tu_only_copy(uint64_t in_tray, const uint8_t *folder, size_t folder_len) {
    (void)folder, (void)folder_len;
    SetLastError(0);
    HANDLE mutex = CreateMutexW(NULL, TRUE, L"Local\\dev.chirag.token-usage");
    if (!mutex) return 1; // opening is safer than leaving when the lock cannot be made
    if (GetLastError() != ERROR_ALREADY_EXISTS) return 1;
    if (in_tray) {
        CloseHandle(mutex);
        return 0;
    }
    for (int i = 0; i <= 50; i++) {
        HWND other = find_window(false);
        if (other) bring_forward(other);
        DWORD wait = WaitForSingleObject(mutex, other || i == 50 ? 0 : 100);
        if (wait == WAIT_OBJECT_0 || wait == WAIT_ABANDONED) return 1;
        if (other) break;
    }
    CloseHandle(mutex);
    return 0;
}
uint64_t tu_place(int32_t *rect, size_t len) {
    HWND hwnd = find_window(true);
    WINDOWPLACEMENT place = {.length = sizeof place};
    if (!hwnd || len < 4 || IsIconic(hwnd) || !IsWindowVisible(hwnd) || !GetWindowPlacement(hwnd, &place)) return 0;
    MONITORINFO monitor = {.cbSize = sizeof monitor};
    GetMonitorInfoW(MonitorFromWindow(hwnd, MONITOR_DEFAULTTONEAREST), &monitor);
    UINT dpi = GetDpiForWindow(hwnd);
    // Workspace coordinates start at the work area; the client size is what ui.app opens with.
    RECT r = place.rcNormalPosition, frame = {0};
    AdjustWindowRectExForDpi(&frame, WS_OVERLAPPEDWINDOW, FALSE, 0, dpi);
    int x = r.left + monitor.rcWork.left - monitor.rcMonitor.left, y = r.top + monitor.rcWork.top - monitor.rcMonitor.top;
    rect[0] = MulDiv(x, 96, (int)dpi);
    rect[1] = MulDiv(y, 96, (int)dpi);
    rect[2] = MulDiv(r.right - r.left - (frame.right - frame.left), 96, (int)dpi);
    rect[3] = MulDiv(r.bottom - r.top - (frame.bottom - frame.top), 96, (int)dpi);
    return 1;
}
uint64_t tu_on_screen(int32_t x, int32_t y, int32_t w, int32_t h) {
    RECT r = {x, y, x + w, y + h};
    return MonitorFromRect(&r, MONITOR_DEFAULTTONULL) != NULL;
}

uint64_t tu_screen(int32_t x, int32_t y, int32_t *rect, size_t len) {
    HMONITOR monitor = MonitorFromPoint((POINT){x, y}, MONITOR_DEFAULTTOPRIMARY);
    MONITORINFO info = {.cbSize = sizeof info};
    UINT dpi = GetDpiForSystem(), other = 0;
    if (len < 4 || !GetMonitorInfoW(monitor, &info)) return 0;
    GetDpiForMonitor(monitor, MDT_EFFECTIVE_DPI, &dpi, &other);
    rect[0] = MulDiv(info.rcWork.left, 96, (int)dpi);
    rect[1] = MulDiv(info.rcWork.top, 96, (int)dpi);
    rect[2] = MulDiv(info.rcWork.right - info.rcWork.left, 96, (int)dpi);
    rect[3] = MulDiv(info.rcWork.bottom - info.rcWork.top, 96, (int)dpi);
    return 1;
}
void tu_leave(void) {
    tu_tray_close();
    ExitProcess(0);
}

// ---- choosing a file or folder, on a thread of its own so the window keeps drawing

typedef struct Pick {
    int32_t id;
    uint32_t kind;
    wchar_t *title, *name;
} Pick;
static DWORD WINAPI pick_thread(void *data) {
    Pick *pick = data;
    char answer[4096] = "";
    IFileDialog *dialog = NULL;
    CoInitializeEx(NULL, COINIT_APARTMENTTHREADED);
    bool save = pick->kind == 2;
    if (SUCCEEDED(CoCreateInstance(save ? &CLSID_FileSaveDialog : &CLSID_FileOpenDialog, NULL, CLSCTX_INPROC_SERVER,
                                   &IID_IFileDialog, (void **)&dialog))) {
        COMDLG_FILTERSPEC csv = {L"CSV", L"*.csv"};
        FILEOPENDIALOGOPTIONS options = 0;
        dialog->lpVtbl->GetOptions(dialog, &options);
        dialog->lpVtbl->SetOptions(dialog, options | FOS_FORCEFILESYSTEM | (pick->kind ? 0 : FOS_PICKFOLDERS));
        if (pick->title[0]) dialog->lpVtbl->SetTitle(dialog, pick->title);
        if (pick->kind) dialog->lpVtbl->SetFileTypes(dialog, 1, &csv);
        if (save) {
            dialog->lpVtbl->SetDefaultExtension(dialog, L"csv");
            dialog->lpVtbl->SetFileName(dialog, pick->name);
        }
        IShellItem *item = NULL;
        wchar_t *path = NULL;
        if (SUCCEEDED(dialog->lpVtbl->Show(dialog, find_window(true))) && SUCCEEDED(dialog->lpVtbl->GetResult(dialog, &item)) &&
            SUCCEEDED(item->lpVtbl->GetDisplayName(item, SIGDN_FILESYSPATH, &path))) {
            int64_t n = narrow(path, (uint8_t *)answer, sizeof answer - 1);
            answer[n > 0 ? n : 0] = 0;
        }
        CoTaskMemFree(path);
        if (item) item->lpVtbl->Release(item);
        dialog->lpVtbl->Release(dialog);
    }
    CoUninitialize();
    tu_push(TU_PICKED, pick->id, 0, 0, 0, answer);
    free(pick->title);
    free(pick->name);
    free(pick);
    return 0;
}
uint64_t tu_pick(int32_t id, uint32_t kind, const uint8_t *title, size_t title_len, const uint8_t *name, size_t name_len) {
    Pick *pick = calloc(1, sizeof *pick);
    *pick = (Pick){id, kind, wide(title, title_len), wide(name, name_len)};
    HANDLE thread = CreateThread(NULL, 0, pick_thread, pick, 0, NULL);
    if (thread) CloseHandle(thread);
    return thread != NULL;
}

// ---- notifications. The name and icon come from the registry, so no shortcut has to carry them.

#define APP_ID L"dev.chirag.token-usage"
#define APP_KEY L"Software\\Classes\\AppUserModelId\\" APP_ID
typedef __x_ABI_CWindows_CUI_CNotifications_CIToastNotification Toast;
typedef __x_ABI_CWindows_CUI_CNotifications_CIToastNotificationFactory ToastFactory;
typedef __x_ABI_CWindows_CUI_CNotifications_CIToastNotificationManagerStatics ToastManager;
typedef __x_ABI_CWindows_CUI_CNotifications_CIToastNotifier Notifier;
typedef __x_ABI_CWindows_CData_CXml_CDom_CIXmlDocument Xml;
typedef __x_ABI_CWindows_CData_CXml_CDom_CIXmlDocumentIO XmlIO;
typedef __FITypedEventHandler_2_Windows__CUI__CNotifications__CToastNotification_IInspectable Clicked;
typedef __FITypedEventHandler_2_Windows__CUI__CNotifications__CToastNotification_Windows__CUI__CNotifications__CToastFailedEventArgs Failed;
typedef __x_ABI_CWindows_CUI_CNotifications_CIToastFailedEventArgs FailedArgs;

// The SDK declares these but ships no library with them.
#define XID(name, a, b, c, ...) const IID name = {a, b, c, {__VA_ARGS__}}
XID(IID___x_ABI_CWindows_CData_CXml_CDom_CIXmlDocument, 0xf7f3a506, 0x1e87, 0x42d6, 0xbc, 0xfb, 0xb8, 0xc8, 0x09, 0xfa, 0x54, 0x94);
XID(IID___x_ABI_CWindows_CData_CXml_CDom_CIXmlDocumentIO, 0x6cd0e74e, 0xee65, 0x4489, 0x9e, 0xbf, 0xca, 0x43, 0xe8, 0x7b, 0xa6, 0x37);
XID(IID___x_ABI_CWindows_CUI_CNotifications_CIToastNotificationFactory, 0x04124b20, 0x82c6, 0x4229, 0xb1, 0x09, 0xfd, 0x9e, 0xd4, 0x66, 0x2b, 0x53);
XID(IID___x_ABI_CWindows_CUI_CNotifications_CIToastNotificationManagerStatics, 0x50ac103f, 0xd235, 0x4598, 0xbb, 0xef, 0x98, 0xfe, 0x4d, 0x1a, 0x3a, 0xd4);
XID(IID___FITypedEventHandler_2_Windows__CUI__CNotifications__CToastNotification_IInspectable, 0xab54de2d, 0x97d9, 0x5528, 0xb6, 0xad, 0x10, 0x5a, 0xfe, 0x15, 0x65, 0x30);
XID(IID___FITypedEventHandler_2_Windows__CUI__CNotifications__CToastNotification_Windows__CUI__CNotifications__CToastFailedEventArgs, 0x95e3e803, 0xc969, 0x5e3a, 0x97, 0x53, 0xea, 0x2a, 0xd2, 0x2a, 0x9a, 0x33);

static void failed_with(HRESULT hr) {
    wchar_t *text = NULL;
    char utf8[512] = "";
    FormatMessageW(FORMAT_MESSAGE_ALLOCATE_BUFFER | FORMAT_MESSAGE_FROM_SYSTEM | FORMAT_MESSAGE_IGNORE_INSERTS, NULL,
                   (DWORD)hr, 0, (wchar_t *)&text, 0, NULL);
    if (text) {
        text[wcscspn(text, L"\r\n")] = 0;
        int64_t n = narrow(text, (uint8_t *)utf8, sizeof utf8 - 1);
        utf8[n > 0 ? n : 0] = 0;
        LocalFree(text);
    }
    if (!utf8[0]) snprintf(utf8, sizeof utf8, "Windows gave error 0x%08lx.", (unsigned long)hr);
    tu_push(TU_ALERT_FAILED, 0, 0, 0, 0, utf8);
}
// Two handlers that live as long as the program, so their counts do not matter.
static HRESULT STDMETHODCALLTYPE clicked_query(Clicked *self, REFIID id, void **out) {
    if (IsEqualIID(id, &IID_IUnknown) || IsEqualIID(id, &IID_IAgileObject) ||
        IsEqualIID(id, &IID___FITypedEventHandler_2_Windows__CUI__CNotifications__CToastNotification_IInspectable)) {
        *out = self;
        return S_OK;
    }
    *out = NULL;
    return E_NOINTERFACE;
}
static ULONG STDMETHODCALLTYPE clicked_count(Clicked *self) { return (void)self, 1; }
static HRESULT STDMETHODCALLTYPE clicked_call(Clicked *self, Toast *toast, IInspectable *args) {
    (void)self, (void)toast, (void)args;
    AllowSetForegroundWindow(GetCurrentProcessId());
    tu_push(TU_ALERT_OPENED, 0, 0, 0, 0, NULL);
    return S_OK;
}
static __FITypedEventHandler_2_Windows__CUI__CNotifications__CToastNotification_IInspectableVtbl clicked_table = {
    clicked_query, clicked_count, clicked_count, clicked_call};
static Clicked on_click = {&clicked_table};
static HRESULT STDMETHODCALLTYPE failed_query(Failed *self, REFIID id, void **out) {
    if (IsEqualIID(id, &IID_IUnknown) || IsEqualIID(id, &IID_IAgileObject) ||
        IsEqualIID(id, &IID___FITypedEventHandler_2_Windows__CUI__CNotifications__CToastNotification_Windows__CUI__CNotifications__CToastFailedEventArgs)) {
        *out = self;
        return S_OK;
    }
    *out = NULL;
    return E_NOINTERFACE;
}
static ULONG STDMETHODCALLTYPE failed_count(Failed *self) { return (void)self, 1; }
static HRESULT STDMETHODCALLTYPE failed_call(Failed *self, Toast *toast, FailedArgs *args) {
    (void)self, (void)toast;
    HRESULT code = E_FAIL;
    if (args) args->lpVtbl->get_ErrorCode(args, &code);
    failed_with(code);
    return S_OK;
}
static __FITypedEventHandler_2_Windows__CUI__CNotifications__CToastNotification_Windows__CUI__CNotifications__CToastFailedEventArgsVtbl
    failed_table = {failed_query, failed_count, failed_count, failed_call};
static Failed on_failure = {&failed_table};

static HRESULT factory(const wchar_t *name, REFIID id, void **out) {
    HSTRING_HEADER header;
    HSTRING text;
    HRESULT hr = WindowsCreateStringReference(name, (UINT32)wcslen(name), &header, &text);
    return SUCCEEDED(hr) ? RoGetActivationFactory(text, id, out) : hr;
}
static HRESULT get_notifier(Notifier **out) {
    HRESULT started = RoInitialize(RO_INIT_MULTITHREADED);
    if (FAILED(started) && started != RPC_E_CHANGED_MODE) return started;
    const wchar_t *name = TITLE;
    RegSetKeyValueW(HKEY_CURRENT_USER, APP_KEY, L"DisplayName", REG_SZ, name, (DWORD)((wcslen(name) + 1) * 2));
    ToastManager *manager = NULL;
    HRESULT hr = factory(RuntimeClass_Windows_UI_Notifications_ToastNotificationManager,
                         &IID___x_ABI_CWindows_CUI_CNotifications_CIToastNotificationManagerStatics, (void **)&manager);
    if (FAILED(hr)) return hr;
    HSTRING_HEADER header;
    HSTRING id;
    WindowsCreateStringReference(APP_ID, (UINT32)wcslen(APP_ID), &header, &id);
    hr = manager->lpVtbl->CreateToastNotifierWithId(manager, id, out);
    manager->lpVtbl->Release(manager);
    return hr;
}
// One of the newest toasts must be kept for a click on it to arrive.
#define KEPT 8
static Toast *shown[KEPT];
static LONG shown_next;

static wchar_t *escape(const uint8_t *s, size_t len) {
    wchar_t *in = wide(s, len);
    wchar_t *out = calloc(wcslen(in) * 5 + 1, sizeof(wchar_t)), *o = out;
    for (wchar_t *c = in; *c; c++) {
        const wchar_t *with = *c == '&' ? L"&amp;" : *c == '<' ? L"&lt;" : *c == '>' ? L"&gt;" : NULL;
        if (with) {
            wcscpy(o, with);
            o += wcslen(with);
        } else {
            *o++ = *c;
        }
    }
    free(in);
    return out;
}
static HRESULT show(const wchar_t *markup) {
    Notifier *notifier = NULL;
    HRESULT hr = get_notifier(&notifier);
    if (FAILED(hr)) return hr;
    IInspectable *object = NULL;
    XmlIO *io = NULL;
    Xml *xml = NULL;
    ToastFactory *toasts = NULL;
    Toast *toast = NULL;
    HSTRING_HEADER header, header2;
    HSTRING class, text;
    EventRegistrationToken token;
    WindowsCreateStringReference(RuntimeClass_Windows_Data_Xml_Dom_XmlDocument,
                                 (UINT32)wcslen(RuntimeClass_Windows_Data_Xml_Dom_XmlDocument), &header, &class);
    WindowsCreateStringReference(markup, (UINT32)wcslen(markup), &header2, &text);
    if (SUCCEEDED(hr = RoActivateInstance(class, &object)) &&
        SUCCEEDED(hr = object->lpVtbl->QueryInterface(object, &IID___x_ABI_CWindows_CData_CXml_CDom_CIXmlDocumentIO, (void **)&io)) &&
        SUCCEEDED(hr = io->lpVtbl->LoadXml(io, text)) &&
        SUCCEEDED(hr = object->lpVtbl->QueryInterface(object, &IID___x_ABI_CWindows_CData_CXml_CDom_CIXmlDocument, (void **)&xml)) &&
        SUCCEEDED(hr = factory(RuntimeClass_Windows_UI_Notifications_ToastNotification,
                               &IID___x_ABI_CWindows_CUI_CNotifications_CIToastNotificationFactory, (void **)&toasts)) &&
        SUCCEEDED(hr = toasts->lpVtbl->CreateToastNotification(toasts, xml, &toast)) &&
        SUCCEEDED(hr = toast->lpVtbl->add_Activated(toast, &on_click, &token)) &&
        SUCCEEDED(hr = toast->lpVtbl->add_Failed(toast, &on_failure, &token)) &&
        SUCCEEDED(hr = notifier->lpVtbl->Show(notifier, toast))) {
        Toast *old = InterlockedExchangePointer((void **)&shown[InterlockedIncrement(&shown_next) % KEPT], toast);
        toast = old;
    }
    if (toast) toast->lpVtbl->Release(toast);
    if (toasts) toasts->lpVtbl->Release(toasts);
    if (xml) xml->lpVtbl->Release(xml);
    if (io) io->lpVtbl->Release(io);
    if (object) object->lpVtbl->Release(object);
    notifier->lpVtbl->Release(notifier);
    return hr;
}
uint64_t tu_notify(const uint8_t *title, size_t title_len, const uint8_t *body, size_t body_len, const uint8_t *icon,
                   size_t icon_len) {
    if (icon_len) {
        wchar_t *path = wide(icon, icon_len);
        RegSetKeyValueW(HKEY_CURRENT_USER, APP_KEY, L"IconUri", REG_SZ, path, (DWORD)((wcslen(path) + 1) * 2));
        free(path);
    }
    wchar_t *t = escape(title, title_len), *b = escape(body, body_len);
    size_t room = wcslen(t) + wcslen(b) + 200;
    wchar_t *markup = calloc(room, sizeof(wchar_t));
    swprintf(markup, room,
             L"<toast><visual><binding template=\"ToastGeneric\"><text>%ls</text><text>%ls</text></binding></visual></toast>", t, b);
    HRESULT hr = show(markup);
    free(markup);
    free(t);
    free(b);
    if (FAILED(hr)) failed_with(hr);
    return SUCCEEDED(hr);
}
uint64_t tu_notify_blocked(void) {
    Notifier *notifier = NULL;
    __x_ABI_CWindows_CUI_CNotifications_CNotificationSetting setting = 0; // Enabled
    // An app that never sent one has no setting yet, which is an error here.
    if (FAILED(get_notifier(&notifier))) return 0;
    HRESULT hr = notifier->lpVtbl->get_Setting(notifier, &setting);
    notifier->lpVtbl->Release(notifier);
    return SUCCEEDED(hr) && setting != 0;
}

// ---- Cursor's saved login

int64_t tu_unwrap(const uint8_t *in, size_t in_len, uint8_t *out, size_t cap) {
    DATA_BLOB sealed = {(DWORD)in_len, (BYTE *)in}, plain = {0};
    if (!CryptUnprotectData(&sealed, NULL, NULL, NULL, NULL, CRYPTPROTECT_UI_FORBIDDEN, &plain) || !plain.pbData) return -1;
    int64_t n = plain.cbData <= cap ? (int64_t)plain.cbData : -1;
    if (n > 0) memcpy(out, plain.pbData, (size_t)n);
    SecureZeroMemory(plain.pbData, plain.cbData);
    LocalFree(plain.pbData);
    return n;
}
int64_t tu_aes_open(const uint8_t *key, size_t key_len, const uint8_t *nonce, size_t nonce_len, const uint8_t *sealed,
                    size_t sealed_len, uint8_t *out, size_t cap) {
    if (key_len != 32 || nonce_len != 12 || sealed_len < 16 || cap < sealed_len - 16) return -1;
    BCRYPT_ALG_HANDLE aes = NULL;
    BCRYPT_KEY_HANDLE handle = NULL;
    ULONG n = 0;
    int64_t done = -1;
    BCRYPT_AUTHENTICATED_CIPHER_MODE_INFO info;
    BCRYPT_INIT_AUTH_MODE_INFO(info);
    info.pbNonce = (PUCHAR)nonce;
    info.cbNonce = 12;
    info.pbTag = (PUCHAR)sealed + sealed_len - 16;
    info.cbTag = 16;
    if (BCryptOpenAlgorithmProvider(&aes, BCRYPT_AES_ALGORITHM, NULL, 0) >= 0 &&
        BCryptSetProperty(aes, BCRYPT_CHAINING_MODE, (PUCHAR)BCRYPT_CHAIN_MODE_GCM, sizeof BCRYPT_CHAIN_MODE_GCM, 0) >= 0 &&
        BCryptGenerateSymmetricKey(aes, &handle, NULL, 0, (PUCHAR)key, 32, 0) >= 0 &&
        BCryptDecrypt(handle, (PUCHAR)sealed, (ULONG)(sealed_len - 16), &info, NULL, 0, out, (ULONG)cap, &n, 0) >= 0)
        done = n;
    if (handle) BCryptDestroyKey(handle);
    if (aes) BCryptCloseAlgorithmProvider(aes, 0);
    return done;
}

// ---- https, with Windows' own TLS, certificates and proxy settings

int64_t tu_http(const uint8_t *request, size_t request_len, const uint8_t *path, size_t path_len, uint64_t *body) {
    *body = 0;
    const uint8_t *at = request, *end = request + request_len;
    size_t len;
    const uint8_t *s = line(&at, end, &len);
    wchar_t *method = wide(s, len);
    s = line(&at, end, &len);
    wchar_t *url = wide(s, len);
    uint64_t connect_ms = number(&at, end), total_ms = number(&at, end), most = number(&at, end), follow = number(&at, end);
    int64_t status = 0;
    HINTERNET session = NULL, connection = NULL, call = NULL;
    HANDLE file = INVALID_HANDLE_VALUE;
    Blob *blob = NULL;
    URL_COMPONENTS parts = {.dwStructSize = sizeof parts, .dwHostNameLength = 1, .dwUrlPathLength = 1, .dwExtraInfoLength = 1};
    wchar_t host[256];
    ULONGLONG deadline = GetTickCount64() + total_ms;
    if (!WinHttpCrackUrl(url, 0, 0, &parts) || parts.nScheme != INTERNET_SCHEME_HTTPS || parts.dwHostNameLength > 255) goto end;
    wmemcpy(host, parts.lpszHostName, parts.dwHostNameLength);
    host[parts.dwHostNameLength] = 0;
    session = WinHttpOpen(NULL, WINHTTP_ACCESS_TYPE_AUTOMATIC_PROXY, NULL, NULL, 0);
    if (!session) goto end;
    WinHttpSetTimeouts(session, (int)connect_ms, (int)connect_ms, (int)total_ms, (int)total_ms);
    connection = WinHttpConnect(session, host, parts.nPort, 0);
    if (!connection) goto end;
    call = WinHttpOpenRequest(connection, method, parts.lpszUrlPath, NULL, NULL, NULL, WINHTTP_FLAG_SECURE);
    if (!call) goto end;
    DWORD unpack = WINHTTP_DECOMPRESSION_FLAG_ALL;
    WinHttpSetOption(call, WINHTTP_OPTION_DECOMPRESSION, &unpack, sizeof unpack);
    DWORD redirects = follow ? WINHTTP_OPTION_REDIRECT_POLICY_DISALLOW_HTTPS_TO_HTTP : WINHTTP_OPTION_REDIRECT_POLICY_NEVER;
    WinHttpSetOption(call, WINHTTP_OPTION_REDIRECT_POLICY, &redirects, sizeof redirects);
    DWORD off = WINHTTP_DISABLE_COOKIES;
    WinHttpSetOption(call, WINHTTP_OPTION_DISABLE_FEATURE, &off, sizeof off);
    while (at < end) {
        s = line(&at, end, &len);
        if (!len) break;
        wchar_t *h = wide(s, len);
        WinHttpAddRequestHeaders(call, h, (DWORD)-1, WINHTTP_ADDREQ_FLAG_ADD | WINHTTP_ADDREQ_FLAG_REPLACE);
        free(h);
    }
    DWORD sent = (DWORD)(end - at);
    if (!WinHttpSendRequest(call, WINHTTP_NO_ADDITIONAL_HEADERS, 0, sent ? (void *)at : NULL, sent, sent, 0) ||
        !WinHttpReceiveResponse(call, NULL))
        goto end;
    DWORD code = 0, size = sizeof code;
    if (!WinHttpQueryHeaders(call, WINHTTP_QUERY_STATUS_CODE | WINHTTP_QUERY_FLAG_NUMBER, NULL, &code, &size, NULL)) goto end;
    if (path_len && code == 200) {
        wchar_t *to = wide(path, path_len);
        file = CreateFileW(to, GENERIC_WRITE, 0, NULL, CREATE_ALWAYS, FILE_ATTRIBUTE_NORMAL, NULL);
        free(to);
        if (file == INVALID_HANDLE_VALUE) {
            status = -2;
            goto end;
        }
    }
    blob = calloc(1, sizeof *blob);
    uint64_t total = 0;
    for (;;) {
        DWORD ready = 0, got = 0, wrote = 0;
        if (GetTickCount64() > deadline || !WinHttpQueryDataAvailable(call, &ready)) goto end;
        if (!ready) break;
        total += ready;
        if (total > most) {
            status = -1;
            goto end;
        }
        if (blob->len + ready > blob->cap) {
            size_t cap = file == INVALID_HANDLE_VALUE ? (blob->cap + ready) * 2 : ready;
            uint8_t *more = realloc(blob->data, cap);
            if (!more) goto end;
            blob->data = more;
            blob->cap = cap;
        }
        if (!WinHttpReadData(call, blob->data + blob->len, ready, &got)) goto end;
        if (file == INVALID_HANDLE_VALUE) blob->len += got;
        else if (!WriteFile(file, blob->data, got, &wrote, NULL) || wrote != got) {
            status = -2;
            goto end;
        }
    }
    if (file != INVALID_HANDLE_VALUE) FlushFileBuffers(file);
    status = code;
    *body = (uint64_t)(uintptr_t)blob;
    blob = NULL;
end:
    if (file != INVALID_HANDLE_VALUE) CloseHandle(file);
    if (call) WinHttpCloseHandle(call);
    if (connection) WinHttpCloseHandle(connection);
    if (session) WinHttpCloseHandle(session);
    if (blob) tu_blob_free((uint64_t)(uintptr_t)blob);
    free(method);
    free(url);
    return status;
}
