// Blood UI 0.0.21's Win32 event wire has no button field. Keep the missing
// presses on the UI thread; never call Blood during a window callback.
#define WIN32_LEAN_AND_MEAN
#include <windows.h>
#include <windowsx.h>
#include <commctrl.h>
#include <stdint.h>
#include <stdlib.h>

enum { CAPACITY = 128, CANCEL = 5 };
static uint64_t events[CAPACITY];
static unsigned head, count, held;
static HWND frame;
static int drag_start, hover, pressed;
static BOOL win11;

// pkg/ui's thread-safe event inbox. The controller joins its worker before
// Window.close, so no callback can outlive this host.
extern uint64_t blood_ui_post_event(uint64_t, uint64_t, uint64_t, int64_t, int64_t);
static uint64_t ui_host;

static void wake_ui(uint64_t host) {
    blood_ui_post_event(host, 1, 0, 0, 0); // EV_TICK
}

// Blood's extern service carries opaque native addresses as u64 on Win64.
uint64_t shell_waker(uint64_t host) {
    ui_host = host;
    return (uintptr_t)wake_ui;
}

// DefWindowProc's modal sizing loop keeps the application inside DispatchMessage.
// pkg/ui cannot replay a viewport-dependent draw there, and CDP cannot run.
// Capture border drags instead. Keep only the latest screen point per UI turn
// so a burst of mouse moves costs one D3D12 swap-chain resize.
static struct {
    int edge;
    POINT start, point;
    RECT original;
    BOOL pending;
    SIZE backing;
    UINT dpi;
    BOOL boosted;
} sizing;

// The address field is an ordinary client-area control and the window class
// has no CS_DBLCLKS, so Windows never sends WM_LBUTTONDBLCLK for it. Match two
// normal down/up clicks against the system double-click time and distance.
// Single-click caret placement and drag selection stay with pkg/ui.
static struct {
    RECT rect; // physical client pixels: full 28-DIP field for double clicks
    RECT cursor; // physical client pixels: centered 24-DIP I-beam text area
    BOOL tracking, second, pending;
    POINT down;
    DWORD down_time;
} address;

// The page's cursor is updated from the browser's pointer state on every UI
// turn. Rects are physical client pixels; code 0 is the default arrow.
static struct {
    RECT rect;
    uint64_t code;
} page;

// Draggable pane divider cursor. Rects are physical client pixels; code 3 is
// horizontal resize (WE), 4 is vertical resize (NS), and 0 turns it off.
static struct {
    RECT rect;
    uint64_t code;
} split;

static void address_down(HWND w, LPARAM lp) {
    POINT p = {GET_X_LPARAM(lp), GET_Y_LPARAM(lp)};
    const DWORD now = (DWORD)GetMessageTime();
    const UINT dpi = GetDpiForWindow(w);
    address.tracking = PtInRect(&address.rect, p);
    address.second = address.pending && now - address.down_time <= GetDoubleClickTime() &&
        2 * labs(p.x - address.down.x) <= GetSystemMetricsForDpi(SM_CXDOUBLECLK, dpi) &&
        2 * labs(p.y - address.down.y) <= GetSystemMetricsForDpi(SM_CYDOUBLECLK, dpi);
    address.down = p;
    address.down_time = now;
    address.pending = FALSE;
}

static BOOL address_move(HWND w, LPARAM lp, BOOL up) {
    if (!address.tracking) return FALSE;
    POINT p = {GET_X_LPARAM(lp), GET_Y_LPARAM(lp)};
    const UINT dpi = GetDpiForWindow(w);
    if (!PtInRect(&address.rect, p) ||
        labs(p.x - address.down.x) > GetSystemMetricsForDpi(SM_CXDRAG, dpi) ||
        labs(p.y - address.down.y) > GetSystemMetricsForDpi(SM_CYDRAG, dpi))
        address.tracking = FALSE;
    if (!up || !address.tracking) return FALSE;
    address.tracking = FALSE;
    address.pending = !address.second;
    return address.second;
}

static int frame_hit(HWND w, LPARAM lp);

// Chromium/Blink cursor codes carried over shell_value(24).
static LPCWSTR page_cursor_id(uint64_t code) {
    switch (code) {
    case 1: return (LPCWSTR)IDC_IBEAM;
    case 2: return (LPCWSTR)IDC_HAND;
    case 3: return (LPCWSTR)IDC_SIZEWE;
    case 4: return (LPCWSTR)IDC_SIZENS;
    case 5: return (LPCWSTR)IDC_CROSS;
    case 6: return (LPCWSTR)IDC_WAIT;
    case 7: return (LPCWSTR)IDC_NO;
    case 8: return (LPCWSTR)IDC_SIZEALL;
    case 9: return (LPCWSTR)IDC_SIZENWSE;
    case 10: return (LPCWSTR)IDC_SIZENESW;
    case 11: return (LPCWSTR)IDC_HELP;
    case 12: return (LPCWSTR)IDC_APPSTARTING;
    default: return (LPCWSTR)IDC_ARROW;
    }
}

// Chromium's Windows cursor rule: the address field gets the real system
// I-beam, the page uses its current cursor code, and tabs/toolbar icons get
// the standard arrow. Nonclient hit codes keep the system's resize and caption
// cursors. Never override another window's cursor or the cursor chosen at the
// start of a drag capture.
static void refresh_cursor(HWND w) {
    if (GetCapture()) return;
    POINT p;
    if (!GetCursorPos(&p)) return;
    const POINT screen = p;
    HWND under = WindowFromPoint(screen);
    // Never override the cursor of an embedded child HWND (e.g. DevTools).
    if (under != w) return;
    if ((GetWindowLongPtrW(w, GWL_STYLE) & WS_CAPTION) &&
        frame_hit(w, MAKELPARAM(screen.x, screen.y)) != HTCLIENT)
        return;
    if (!ScreenToClient(w, &p)) return;
    RECT client;
    if (!GetClientRect(w, &client) || !PtInRect(&client, p)) return;
    LPCWSTR id = (LPCWSTR)IDC_ARROW;
    if (PtInRect(&address.cursor, p)) id = (LPCWSTR)IDC_IBEAM;
    else if (split.code && PtInRect(&split.rect, p))
        id = split.code == 3 ? (LPCWSTR)IDC_SIZEWE : (LPCWSTR)IDC_SIZENS;
    else if (PtInRect(&page.rect, p)) id = page_cursor_id(page.code);
    SetCursor(LoadCursorW(NULL, id));
}

static BOOL place(HWND w, RECT r) {
    RECT current;
    if (!GetWindowRect(w, &current) || EqualRect(&current, &r)) return FALSE;
    return SetWindowPos(w, NULL, r.left, r.top, r.right - r.left, r.bottom - r.top,
                        SWP_NOZORDER | SWP_NOACTIVATE | SWP_NOCOPYBITS);
}

static void end_resize(HWND w) {
    sizing.edge = 0;
    sizing.pending = FALSE;
    if (sizing.boosted) {
        SetThreadPriority(GetCurrentThread(), THREAD_PRIORITY_NORMAL);
        sizing.boosted = FALSE;
    }
    if (sizing.dpi) {
        sizing.dpi = 0;
        RECT r;
        if (!IsIconic(w) && GetClientRect(w, &r))
            SendMessageW(w, WM_SIZE, IsZoomed(w) ? SIZE_MAXIMIZED : SIZE_RESTORED,
                         MAKELPARAM(r.right, r.bottom));
    }
    if (GetCapture() == w) ReleaseCapture();
}

// A DirectComposition visual is clipped by the HWND, with no scaling. Keep
// its swap chain at the high-water mark during capture. pkg/ui handles the
// backing allocation, while EV_RESIZE always describes the visible viewport.
// The HWND swap-chain fallback stretches to fit, so it must stay exact.
static LRESULT drag_size(HWND w, WPARAM wp, LPARAM lp) {
    const UINT dpi = sizing.dpi;
    const int width = MulDiv(LOWORD(lp), 96, dpi);
    const int height = MulDiv(HIWORD(lp), 96, dpi);
    if (width > sizing.backing.cx || height > sizing.backing.cy) {
        if (width > sizing.backing.cx) sizing.backing.cx = width + 128;
        if (height > sizing.backing.cy) sizing.backing.cy = height + 128;
        DefSubclassProc(w, WM_SIZE, wp, MAKELPARAM(MulDiv(sizing.backing.cx, dpi, 96),
                                                  MulDiv(sizing.backing.cy, dpi, 96)));
    }
    // Consecutive resize events coalesce in the host inbox.
    if (blood_ui_post_event(ui_host, 2, 0, width * 16, height * 16)) return 0;
    sizing.dpi = 0;
    return DefSubclassProc(w, WM_SIZE, wp, lp);
}

uint64_t shell_backing_size(void) {
    if (!sizing.dpi) return 0;
    return ((uint64_t)sizing.backing.cx << 32) | (uint32_t)sizing.backing.cy;
}

uint64_t shell_apply_resize(void) {
    if (!frame || !sizing.pending) return 0;
    sizing.pending = FALSE;
    const int edge = sizing.edge;
    if (!edge || IsZoomed(frame) || IsIconic(frame)) return 0;
    MINMAXINFO limits = {0};
    SendMessageW(frame, WM_GETMINMAXINFO, 0, (LPARAM)&limits);
    const LONG dx = sizing.point.x - sizing.start.x;
    const LONG dy = sizing.point.y - sizing.start.y;
    RECT r = sizing.original;
    if (edge == HTLEFT || edge == HTTOPLEFT || edge == HTBOTTOMLEFT)
        r.left = min(r.left + dx, r.right - limits.ptMinTrackSize.x);
    if (edge == HTRIGHT || edge == HTTOPRIGHT || edge == HTBOTTOMRIGHT)
        r.right = max(r.right + dx, r.left + limits.ptMinTrackSize.x);
    if (edge == HTTOP || edge == HTTOPLEFT || edge == HTTOPRIGHT)
        r.top = min(r.top + dy, r.bottom - limits.ptMinTrackSize.y);
    if (edge == HTBOTTOM || edge == HTBOTTOMLEFT || edge == HTBOTTOMRIGHT)
        r.bottom = max(r.bottom + dy, r.top + limits.ptMinTrackSize.y);
    return place(frame, r);
}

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
    case WM_SIZE:
        if (sizing.dpi) {
            if (wp == SIZE_RESTORED && GetDpiForWindow(w) == sizing.dpi &&
                LOWORD(lp) && HIWORD(lp) && LOWORD(lp) < 15872 && HIWORD(lp) < 15872)
                return drag_size(w, wp, lp);
            sizing.dpi = 0;
        }
        break;
    case WM_DPICHANGED:
        sizing.dpi = 0;
        break;
    case WM_NCACTIVATE:
        // Keep the system caption from being painted over our tab strip.
        return DefSubclassProc(w, msg, wp, -1);
    case WM_NCPAINT:
        return 0;
    case WM_GETMINMAXINFO: {
        LRESULT result = DefSubclassProc(w, msg, wp, lp);
        // pkg/ui budgets a standard title bar; ours lives in the client area.
        if (GetWindowLongPtrW(w, GWL_STYLE) & WS_CAPTION) {
            MINMAXINFO *limits = (MINMAXINFO *)lp;
            const UINT dpi = GetDpiForWindow(w);
            const int top = GetSystemMetricsForDpi(SM_CYCAPTION, dpi) +
                            GetSystemMetricsForDpi(SM_CYSIZEFRAME, dpi) +
                            GetSystemMetricsForDpi(SM_CXPADDEDBORDER, dpi);
            if (limits->ptMinTrackSize.y > top) limits->ptMinTrackSize.y -= top;
        }
        return result;
    }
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
    case WM_SETCURSOR:
        if (LOWORD(lp) != HTCLIENT) return DefSubclassProc(w, msg, wp, lp);
        // Capture (address selection, right/middle drag, border resize) owns
        // the cursor until it ends; do not change it, especially outside the
        // window. Otherwise apply the client-area cursor only while the
        // pointer is actually over this window.
        if (!GetCapture()) refresh_cursor(w);
        return TRUE;
    case WM_NCMOUSEMOVE: {
        hover = caption_id(wp);
        TRACKMOUSEEVENT t = {sizeof(t), TME_LEAVE | TME_NONCLIENT, w, 0};
        TrackMouseEvent(&t);
        break; // Let Windows handle Snap Layouts over HTMAXBUTTON.
    }
    case WM_NCMOUSELEAVE: hover = 0; break;
    case WM_MOUSELEAVE:
        // The pinned host consumes this notification without forwarding it.
        if (GetCapture() != w && count < CAPACITY)
            events[(head + count++) % CAPACITY] = 6;
        break;
    case WM_NCLBUTTONDOWN:
        address.pending = FALSE;
        if (wp >= HTLEFT && wp <= HTBOTTOMRIGHT && !IsZoomed(w) &&
            (GetWindowLongPtrW(w, GWL_STYLE) & WS_THICKFRAME) &&
            GetWindowRect(w, &sizing.original)) {
            SetCapture(w);
            if (GetCapture() != w) break;
            hover = pressed = 0;
            sizing.edge = (int)wp;
            sizing.start = (POINT){GET_X_LPARAM(lp), GET_Y_LPARAM(lp)};
            sizing.pending = FALSE;
            // Compete with CPU-bound applications only for the duration of
            // the gesture. Leave the engine and all other threads alone.
            sizing.boosted = GetThreadPriority(GetCurrentThread()) == THREAD_PRIORITY_NORMAL &&
                SetThreadPriority(GetCurrentThread(), THREAD_PRIORITY_ABOVE_NORMAL);
            RECT r;
            if (ui_host && (GetWindowLongPtrW(w, GWL_EXSTYLE) & WS_EX_NOREDIRECTIONBITMAP) &&
                GetClientRect(w, &r)) {
                sizing.dpi = GetDpiForWindow(w);
                sizing.backing.cx = MulDiv(r.right, 96, sizing.dpi);
                sizing.backing.cy = MulDiv(r.bottom, 96, sizing.dpi);
            }
            return 0;
        }
        // fall through
    case WM_NCLBUTTONDBLCLK:
        if (caption_id(wp)) {
            pressed = hover = caption_id(wp);
            SetCapture(w);
            return 0;
        }
        break;
    case WM_LBUTTONDOWN:
        if (!sizing.edge && !pressed) address_down(w, lp);
        break;
    case WM_MOUSEMOVE:
    case WM_LBUTTONUP:
        if (sizing.edge) {
            // Moving the window can also generate a hover at the cursor.
            // Only a held drag or its final release supplies a new position.
            if (msg == WM_MOUSEMOVE && !(wp & MK_LBUTTON)) return 0;
            POINT p = {GET_X_LPARAM(lp), GET_Y_LPARAM(lp)};
            if (ClientToScreen(w, &p)) {
                sizing.point = p;
                if (!sizing.pending && msg == WM_MOUSEMOVE) wake_ui(ui_host);
                sizing.pending = TRUE;
            }
            if (msg == WM_LBUTTONUP) {
                shell_apply_resize();
                end_resize(w);
            }
            return 0;
        }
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
        if (address_move(w, lp, msg == WM_LBUTTONUP)) {
            // Route the existing Ctrl+L binding after the pointer release
            // and before any typing already waiting in the same batch.
            LRESULT result = DefSubclassProc(w, msg, wp, lp);
            blood_ui_post_event(ui_host, 7, 1, 'l', 0); // EV_KEY, UI_MOD_CMD
            return result;
        }
        hover = 0;
        break;
    case WM_RBUTTONDOWN: case WM_RBUTTONUP:
    case WM_MBUTTONDOWN: case WM_MBUTTONUP: {
        if (sizing.edge) return 0;
        address.pending = FALSE;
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
    case WM_KEYDOWN:
        address.pending = FALSE;
        if (sizing.edge) {
            if (wp == VK_ESCAPE) {
                end_resize(w);
                place(w, sizing.original);
            }
            return 0;
        }
        break;
    case WM_CANCELMODE: case WM_CAPTURECHANGED: case WM_KILLFOCUS:
        if (sizing.edge) end_resize(w);
        pressed = 0;
        if (held) cancel();
        address.tracking = FALSE;
        if (msg != WM_CAPTURECHANGED) address.pending = FALSE;
        else refresh_cursor(w);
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
    // Keep child HWNDs (embedded DevTools) painted above the D3D12
    // DirectComposition visual instead of being covered by the frame.
    SetWindowLongPtrW(w, GWL_STYLE, GetWindowLongPtrW(w, GWL_STYLE) | WS_CLIPCHILDREN);
    return SetWindowPos(w, NULL, 0, 0, outer.right - outer.left, client.bottom + edge,
                        SWP_FRAMECHANGED | SWP_NOZORDER | SWP_NOACTIVATE | SWP_NOMOVE);
}

uint64_t shell_frame_hwnd(void) {
    return (uint64_t)(uintptr_t)frame;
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

void shell_address_bounds(uint64_t x, uint64_t y, uint64_t width, uint64_t height) {
    if (!frame) return;
    const UINT dpi = GetDpiForWindow(frame);
    RECT rect = {MulDiv((int)x, dpi, 96), MulDiv((int)y, dpi, 96),
                 MulDiv((int)(x + width), dpi, 96), MulDiv((int)(y + height), dpi, 96)};
    if (!EqualRect(&address.rect, &rect)) {
        address.pending = address.tracking = FALSE;
        address.rect = rect;
        // Chromium's text view is 24 DIP high, centered in the 34-DIP
        // location bar (y+5..y+29). Blood's field is 28 DIP, so inset 2 DIP
        // top and bottom; double-click tracking keeps the full field rect.
        const int height = MulDiv(24, dpi, 96);
        const int inset = (rect.bottom - rect.top - height) / 2;
        address.cursor = rect;
        if (inset > 0) {
            address.cursor.top = rect.top + inset;
            address.cursor.bottom = address.cursor.top + height;
        }
        // A stationary pointer gets no WM_SETCURSOR when the field appears,
        // disappears, or moves (menu, resize, DPI change); refresh it now.
        refresh_cursor(frame);
    }
}

void shell_page_cursor(uint64_t x, uint64_t y, uint64_t width, uint64_t height, uint64_t code) {
    if (!frame) return;
    const UINT dpi = GetDpiForWindow(frame);
    RECT rect = {MulDiv((int)x, dpi, 96), MulDiv((int)y, dpi, 96),
                 MulDiv((int)(x + width), dpi, 96), MulDiv((int)(y + height), dpi, 96)};
    if (code > 12) code = 0;
    if (!EqualRect(&page.rect, &rect) || page.code != code) {
        page.rect = rect;
        page.code = code;
        // Cursor changes under a stationary pointer do not produce
        // WM_SETCURSOR; refresh immediately when the page rect or code moves.
        refresh_cursor(frame);
    }
}

void shell_split_cursor(uint64_t x, uint64_t y, uint64_t width, uint64_t height, uint64_t code) {
    if (!frame) return;
    const UINT dpi = GetDpiForWindow(frame);
    RECT rect = {MulDiv((int)x, dpi, 96), MulDiv((int)y, dpi, 96),
                 MulDiv((int)(x + width), dpi, 96), MulDiv((int)(y + height), dpi, 96)};
    if (code != 3 && code != 4) code = 0;
    if (!EqualRect(&split.rect, &rect) || split.code != code) {
        split.rect = rect;
        split.code = code;
        refresh_cursor(frame);
    }
}
