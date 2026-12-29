// Blood UI 0.0.21's Win32 event wire has no button field. Keep the missing
// presses on the UI thread; never call Blood during a window callback.
#define WIN32_LEAN_AND_MEAN
#include <windows.h>
#include <windowsx.h>
#include <commctrl.h>
#include <stdint.h>

enum { CAPACITY = 128, CANCEL = 5 };
static uint64_t events[CAPACITY];
static unsigned head, count, held;
static HWND frame;
static int drag_start, hover, pressed;
static BOOL win11;

// Chromium window_frame_util.h / windows_caption_button.cc. The latter two
// buttons include one DIP of leading spacing in their hit bounds.
static int frame_hit(HWND w, LPARAM lp) {
    POINT p = {GET_X_LPARAM(lp), GET_Y_LPARAM(lp)};
    ScreenToClient(w, &p);
    RECT r;
    GetClientRect(w, &r);
    const UINT dpi = GetDpiForWindow(w);
    const int x = MulDiv(p.x, 96, dpi), y = MulDiv(p.y, 96, dpi);
    const int right = MulDiv(r.right - p.x, 96, dpi);
    if (!IsZoomed(w)) {
        const int corner = MulDiv(16, dpi, 96);
        const BOOL top = y < 6, bottom = p.y >= r.bottom;
        if (p.x < 0 || ((top || bottom) && p.x < corner))
            return top ? HTTOPLEFT : bottom ? HTBOTTOMLEFT : HTLEFT;
        if (p.x >= r.right || ((top || bottom) && p.x >= r.right - corner))
            return top ? HTTOPRIGHT : bottom ? HTBOTTOMRIGHT : HTRIGHT;
        if (top) return HTTOP;
        if (bottom) return HTBOTTOM;
    }
    if (y < 40 && right <= 137)
        return right <= 46 ? HTCLOSE : right <= 92 ? HTMAXBUTTON : HTMINBUTTON;
    if (y < 40 && x >= drag_start) return HTCAPTION;
    return HTCLIENT;
}

static int caption_id(WPARAM hit) {
    return hit == HTMINBUTTON ? 1 : hit == HTMAXBUTTON ? 2 : hit == HTCLOSE ? 3 : 0;
}

static void cancel(void) {
    head = count = held = 0;
    events[count++] = CANCEL;
}

static LRESULT CALLBACK buttons(HWND w, UINT msg, WPARAM wp, LPARAM lp,
                                UINT_PTR id, DWORD_PTR data) {
    (void)data;
    switch (msg) {
    case WM_NCCALCSIZE:
        if (wp && (GetWindowLongPtrW(w, GWL_STYLE) & WS_CAPTION)) {
            RECT *r = &((NCCALCSIZE_PARAMS *)lp)->rgrc[0];
            const UINT dpi = GetDpiForWindow(w);
            const int edge = GetSystemMetricsForDpi(SM_CXSIZEFRAME, dpi) +
                             GetSystemMetricsForDpi(SM_CXPADDEDBORDER, dpi);
            r->left += edge;
            r->right -= edge;
            r->bottom -= edge;
            if (IsZoomed(w)) r->top += edge;
            return 0;
        }
        break;
    case WM_NCHITTEST:
        if (GetWindowLongPtrW(w, GWL_STYLE) & WS_CAPTION) return frame_hit(w, lp);
        return HTCLIENT;
    case WM_NCMOUSEMOVE: {
        hover = caption_id(wp);
        TRACKMOUSEEVENT t = {sizeof(t), TME_LEAVE | TME_NONCLIENT, w, 0};
        TrackMouseEvent(&t);
        break; // Let Windows handle Snap Layouts over HTMAXBUTTON.
    }
    case WM_NCMOUSELEAVE: hover = 0; break;
    case WM_NCLBUTTONDOWN:
    case WM_NCLBUTTONDBLCLK:
        if (caption_id(wp)) {
            pressed = hover = caption_id(wp);
            SetCapture(w);
            return 0;
        }
        break;
    case WM_MOUSEMOVE:
    case WM_LBUTTONUP:
        if (pressed) {
            POINT p = {GET_X_LPARAM(lp), GET_Y_LPARAM(lp)};
            ClientToScreen(w, &p);
            hover = caption_id(frame_hit(w, MAKELPARAM(p.x, p.y)));
            if (msg == WM_LBUTTONUP) {
                const int command = pressed == 1 ? SC_MINIMIZE : pressed == 3 ? SC_CLOSE :
                                    IsZoomed(w) ? SC_RESTORE : SC_MAXIMIZE;
                const BOOL activate = pressed == hover;
                pressed = hover = 0;
                ReleaseCapture();
                if (activate) PostMessageW(w, WM_SYSCOMMAND, command, 0);
            }
            return 0;
        }
        hover = 0;
        break;
    case WM_RBUTTONDOWN: case WM_RBUTTONUP:
    case WM_MBUTTONDOWN: case WM_MBUTTONUP: {
        const unsigned bit = msg == WM_RBUTTONDOWN || msg == WM_RBUTTONUP ? 2 : 4;
        const BOOL down = msg == WM_RBUTTONDOWN || msg == WM_MBUTTONDOWN;
        if (count == CAPACITY) {
            cancel();
            if (GetCapture() == w) ReleaseCapture();
            return 0;
        }
        if (down) {
            held |= bit;
            SetCapture(w);
        } else {
            if (!(held & bit)) return 0;
            held &= ~bit;
            if (!held && !(wp & MK_LBUTTON) && GetCapture() == w) ReleaseCapture();
        }
        const unsigned mods = (GetKeyState(VK_MENU) < 0 ? 1 : 0) |
                              (wp & MK_CONTROL ? 2 : 0) | (wp & MK_SHIFT ? 8 : 0);
        const int dpi = (int)GetDpiForWindow(w);
        const int x = MulDiv(GET_X_LPARAM(lp), 96, dpi ? dpi : 96);
        const int y = MulDiv(GET_Y_LPARAM(lp), 96, dpi ? dpi : 96);
        // 1/2 right down/up, 3/4 middle down/up. Bias signed coordinates.
        events[(head + count++) % CAPACITY] = (bit - (unsigned)down) |
            (mods << 8) | ((uint64_t)(uint16_t)(x + 32768) << 16) |
            ((uint64_t)(uint16_t)(y + 32768) << 32);
        return 0;
    }
    case WM_CANCELMODE: case WM_CAPTURECHANGED: case WM_KILLFOCUS:
        pressed = 0;
        if (held) cancel();
        break;
    case WM_NCDESTROY:
        frame = NULL;
        RemoveWindowSubclass(w, buttons, id);
        break;
    }
    return DefSubclassProc(w, msg, wp, lp);
}

static BOOL CALLBACK find_window(HWND w, LPARAM arg) {
    WCHAR name[64];
    if (GetClassNameW(w, name, 64) && !lstrcmpW(name, L"BloodUiWindowClass") && !GetWindow(w, GW_OWNER)) {
        *(HWND *)arg = w;
        return FALSE;
    }
    return TRUE;
}

uint64_t shell_buttons_attach(void) {
    HWND w = NULL;
    EnumThreadWindows(GetCurrentThreadId(), find_window, (LPARAM)&w);
    if (!w || !SetWindowSubclass(w, buttons, 1, 0)) return 0;
    frame = w;
    OSVERSIONINFOW version = {sizeof(version)};
    typedef LONG (WINAPI *VersionFn)(OSVERSIONINFOW *);
    VersionFn get_version = (VersionFn)GetProcAddress(GetModuleHandleW(L"ntdll.dll"), "RtlGetVersion");
    win11 = get_version && get_version(&version) == 0 && version.dwBuildNumber >= 22000;
    // Keep pkg/ui's requested client area when removing the separate caption.
    RECT outer, client;
    GetWindowRect(w, &outer);
    GetClientRect(w, &client);
    const UINT dpi = GetDpiForWindow(w);
    const int edge = GetSystemMetricsForDpi(SM_CYSIZEFRAME, dpi) +
                     GetSystemMetricsForDpi(SM_CXPADDEDBORDER, dpi);
    return SetWindowPos(w, NULL, 0, 0, outer.right - outer.left, client.bottom + edge,
                        SWP_FRAMECHANGED | SWP_NOZORDER | SWP_NOACTIVATE | SWP_NOMOVE);
}

uint64_t shell_frame_state(uint64_t start) {
    if (!frame) return 0;
    drag_start = (int)start;
    return ((uint64_t)GetDpiForWindow(frame) << 16) | (win11 ? 256 : 0) |
           (IsZoomed(frame) ? 128 : 0) | ((GetWindowLongPtrW(frame, GWL_STYLE) & WS_CAPTION) ? 0 : 64) |
           (pressed << 2) | hover;
}

uint64_t shell_button_next(void) {
    if (!count) return 0;
    const uint64_t event = events[head];
    head = (head + 1) % CAPACITY;
    --count;
    return event;
}
