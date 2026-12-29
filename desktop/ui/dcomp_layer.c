// Keep Blood's DirectComposition swap chain behind child HWNDs.
//
// pkg/ui/win/shell_win.c (Blood 0.0.21) attaches the D3D12 swap chain to the
// window with CreateTargetForHwnd(hwnd, TRUE, ...). A topmost visual is
// composited above every child window, including the embedded WebView2
// DevTools HWND, so the opaque Blood dock pane hides the inspector.
//
// The pinned package stays unchanged. This file defines the dcomp.dll entry
// point the shell imports and wraps the returned IDCompositionDevice so the
// topmost flag is FALSE: the visual is still shown through the
// WS_EX_NOREDIRECTIONBITMAP window, but behind its children. Every other
// IDCompositionDevice method passes through unchanged.
#define WIN32_LEAN_AND_MEAN
#include <windows.h>
#include <objbase.h>
#include <dxgiformat.h>
#include <dxgicommon.h>
#include <stddef.h>

typedef enum DXGI_ALPHA_MODE {
    DXGI_ALPHA_MODE_UNSPECIFIED = 0,
    DXGI_ALPHA_MODE_PREMULTIPLIED = 1,
    DXGI_ALPHA_MODE_STRAIGHT = 2,
    DXGI_ALPHA_MODE_IGNORE = 3,
    DXGI_ALPHA_MODE_FORCE_DWORD = 0xffffffff
} DXGI_ALPHA_MODE;

typedef struct DCOMPOSITION_FRAME_STATISTICS {
    LARGE_INTEGER lastFrameTime;
    DXGI_RATIONAL currentCompositionRate;
    LARGE_INTEGER currentTime;
    LARGE_INTEGER timeFrequency;
    LARGE_INTEGER nextEstimatedFrameTime;
} DCOMPOSITION_FRAME_STATISTICS;

typedef struct IDXGIDevice IDXGIDevice;
typedef struct IDCompositionTarget IDCompositionTarget;
typedef struct IDCompositionVisual IDCompositionVisual;
typedef struct IDCompositionSurface IDCompositionSurface;
typedef struct IDCompositionVirtualSurface IDCompositionVirtualSurface;
typedef struct IDCompositionTranslateTransform IDCompositionTranslateTransform;
typedef struct IDCompositionScaleTransform IDCompositionScaleTransform;
typedef struct IDCompositionRotateTransform IDCompositionRotateTransform;
typedef struct IDCompositionSkewTransform IDCompositionSkewTransform;
typedef struct IDCompositionMatrixTransform IDCompositionMatrixTransform;
typedef struct IDCompositionTransform IDCompositionTransform;
typedef struct IDCompositionTranslateTransform3D IDCompositionTranslateTransform3D;
typedef struct IDCompositionScaleTransform3D IDCompositionScaleTransform3D;
typedef struct IDCompositionRotateTransform3D IDCompositionRotateTransform3D;
typedef struct IDCompositionMatrixTransform3D IDCompositionMatrixTransform3D;
typedef struct IDCompositionTransform3D IDCompositionTransform3D;
typedef struct IDCompositionEffectGroup IDCompositionEffectGroup;
typedef struct IDCompositionRectangleClip IDCompositionRectangleClip;
typedef struct IDCompositionAnimation IDCompositionAnimation;

typedef struct BloodDCompDevice BloodDCompDevice;

// Full IDCompositionDevice vtable, matching dcomp.h (27 slots including
// IUnknown). Keep the order and signatures in sync with the Windows SDK.
typedef struct BloodDCompDeviceVtbl {
    HRESULT (STDMETHODCALLTYPE *QueryInterface)(BloodDCompDevice *, REFIID, void **);
    ULONG   (STDMETHODCALLTYPE *AddRef)(BloodDCompDevice *);
    ULONG   (STDMETHODCALLTYPE *Release)(BloodDCompDevice *);
    HRESULT (STDMETHODCALLTYPE *Commit)(BloodDCompDevice *);
    HRESULT (STDMETHODCALLTYPE *WaitForCommitCompletion)(BloodDCompDevice *);
    HRESULT (STDMETHODCALLTYPE *GetFrameStatistics)(BloodDCompDevice *, DCOMPOSITION_FRAME_STATISTICS *);
    HRESULT (STDMETHODCALLTYPE *CreateTargetForHwnd)(BloodDCompDevice *, HWND, BOOL, IDCompositionTarget **);
    HRESULT (STDMETHODCALLTYPE *CreateVisual)(BloodDCompDevice *, IDCompositionVisual **);
    HRESULT (STDMETHODCALLTYPE *CreateSurface)(BloodDCompDevice *, UINT, UINT, DXGI_FORMAT, DXGI_ALPHA_MODE, IDCompositionSurface **);
    HRESULT (STDMETHODCALLTYPE *CreateVirtualSurface)(BloodDCompDevice *, UINT, UINT, DXGI_FORMAT, DXGI_ALPHA_MODE, IDCompositionVirtualSurface **);
    HRESULT (STDMETHODCALLTYPE *CreateSurfaceFromHandle)(BloodDCompDevice *, HANDLE, IUnknown **);
    HRESULT (STDMETHODCALLTYPE *CreateSurfaceFromHwnd)(BloodDCompDevice *, HWND, IUnknown **);
    HRESULT (STDMETHODCALLTYPE *CreateTranslateTransform)(BloodDCompDevice *, IDCompositionTranslateTransform **);
    HRESULT (STDMETHODCALLTYPE *CreateScaleTransform)(BloodDCompDevice *, IDCompositionScaleTransform **);
    HRESULT (STDMETHODCALLTYPE *CreateRotateTransform)(BloodDCompDevice *, IDCompositionRotateTransform **);
    HRESULT (STDMETHODCALLTYPE *CreateSkewTransform)(BloodDCompDevice *, IDCompositionSkewTransform **);
    HRESULT (STDMETHODCALLTYPE *CreateMatrixTransform)(BloodDCompDevice *, IDCompositionMatrixTransform **);
    HRESULT (STDMETHODCALLTYPE *CreateTransformGroup)(BloodDCompDevice *, IDCompositionTransform **, UINT, IDCompositionTransform **);
    HRESULT (STDMETHODCALLTYPE *CreateTranslateTransform3D)(BloodDCompDevice *, IDCompositionTranslateTransform3D **);
    HRESULT (STDMETHODCALLTYPE *CreateScaleTransform3D)(BloodDCompDevice *, IDCompositionScaleTransform3D **);
    HRESULT (STDMETHODCALLTYPE *CreateRotateTransform3D)(BloodDCompDevice *, IDCompositionRotateTransform3D **);
    HRESULT (STDMETHODCALLTYPE *CreateMatrixTransform3D)(BloodDCompDevice *, IDCompositionMatrixTransform3D **);
    HRESULT (STDMETHODCALLTYPE *CreateTransform3DGroup)(BloodDCompDevice *, IDCompositionTransform3D **, UINT, IDCompositionTransform3D **);
    HRESULT (STDMETHODCALLTYPE *CreateEffectGroup)(BloodDCompDevice *, IDCompositionEffectGroup **);
    HRESULT (STDMETHODCALLTYPE *CreateRectangleClip)(BloodDCompDevice *, IDCompositionRectangleClip **);
    HRESULT (STDMETHODCALLTYPE *CreateAnimation)(BloodDCompDevice *, IDCompositionAnimation **);
    HRESULT (STDMETHODCALLTYPE *CheckDeviceState)(BloodDCompDevice *, BOOL *);
} BloodDCompDeviceVtbl;

struct BloodDCompDevice {
    const BloodDCompDeviceVtbl *lpVtbl;
};

typedef struct DeviceShim {
    const BloodDCompDeviceVtbl *lpVtbl;
    LONG refs;
    BloodDCompDevice *real;
} DeviceShim;

static const GUID IID_IUnknown_Shim =
    { 0x00000000u, 0x0000u, 0x0000u, { 0xC0u, 0x00u, 0x00u, 0x00u, 0x00u, 0x00u, 0x00u, 0x46u } };
static const GUID IID_IDCompositionDevice_Shim =
    { 0xC37EA93Au, 0xE7AAu, 0x450Du, { 0xB1u, 0x6Fu, 0x97u, 0x46u, 0xCBu, 0x04u, 0x07u, 0xF3u } };

_Static_assert(offsetof(DeviceShim, lpVtbl) == 0u, "DeviceShim must start with the interface vtable");
_Static_assert(offsetof(BloodDCompDeviceVtbl, QueryInterface) == 0u * sizeof(void *), "QueryInterface slot");
_Static_assert(offsetof(BloodDCompDeviceVtbl, AddRef) == 1u * sizeof(void *), "AddRef slot");
_Static_assert(offsetof(BloodDCompDeviceVtbl, Release) == 2u * sizeof(void *), "Release slot");
_Static_assert(offsetof(BloodDCompDeviceVtbl, Commit) == 3u * sizeof(void *), "Commit slot");
_Static_assert(offsetof(BloodDCompDeviceVtbl, WaitForCommitCompletion) == 4u * sizeof(void *), "WaitForCommitCompletion slot");
_Static_assert(offsetof(BloodDCompDeviceVtbl, GetFrameStatistics) == 5u * sizeof(void *), "GetFrameStatistics slot");
_Static_assert(offsetof(BloodDCompDeviceVtbl, CreateTargetForHwnd) == 6u * sizeof(void *), "CreateTargetForHwnd slot");
_Static_assert(offsetof(BloodDCompDeviceVtbl, CreateVisual) == 7u * sizeof(void *), "CreateVisual slot");
_Static_assert(offsetof(BloodDCompDeviceVtbl, CreateSurface) == 8u * sizeof(void *), "CreateSurface slot");
_Static_assert(offsetof(BloodDCompDeviceVtbl, CreateVirtualSurface) == 9u * sizeof(void *), "CreateVirtualSurface slot");
_Static_assert(offsetof(BloodDCompDeviceVtbl, CreateSurfaceFromHandle) == 10u * sizeof(void *), "CreateSurfaceFromHandle slot");
_Static_assert(offsetof(BloodDCompDeviceVtbl, CreateSurfaceFromHwnd) == 11u * sizeof(void *), "CreateSurfaceFromHwnd slot");
_Static_assert(offsetof(BloodDCompDeviceVtbl, CreateTranslateTransform) == 12u * sizeof(void *), "CreateTranslateTransform slot");
_Static_assert(offsetof(BloodDCompDeviceVtbl, CreateScaleTransform) == 13u * sizeof(void *), "CreateScaleTransform slot");
_Static_assert(offsetof(BloodDCompDeviceVtbl, CreateRotateTransform) == 14u * sizeof(void *), "CreateRotateTransform slot");
_Static_assert(offsetof(BloodDCompDeviceVtbl, CreateSkewTransform) == 15u * sizeof(void *), "CreateSkewTransform slot");
_Static_assert(offsetof(BloodDCompDeviceVtbl, CreateMatrixTransform) == 16u * sizeof(void *), "CreateMatrixTransform slot");
_Static_assert(offsetof(BloodDCompDeviceVtbl, CreateTransformGroup) == 17u * sizeof(void *), "CreateTransformGroup slot");
_Static_assert(offsetof(BloodDCompDeviceVtbl, CreateTranslateTransform3D) == 18u * sizeof(void *), "CreateTranslateTransform3D slot");
_Static_assert(offsetof(BloodDCompDeviceVtbl, CreateScaleTransform3D) == 19u * sizeof(void *), "CreateScaleTransform3D slot");
_Static_assert(offsetof(BloodDCompDeviceVtbl, CreateRotateTransform3D) == 20u * sizeof(void *), "CreateRotateTransform3D slot");
_Static_assert(offsetof(BloodDCompDeviceVtbl, CreateMatrixTransform3D) == 21u * sizeof(void *), "CreateMatrixTransform3D slot");
_Static_assert(offsetof(BloodDCompDeviceVtbl, CreateTransform3DGroup) == 22u * sizeof(void *), "CreateTransform3DGroup slot");
_Static_assert(offsetof(BloodDCompDeviceVtbl, CreateEffectGroup) == 23u * sizeof(void *), "CreateEffectGroup slot");
_Static_assert(offsetof(BloodDCompDeviceVtbl, CreateRectangleClip) == 24u * sizeof(void *), "CreateRectangleClip slot");
_Static_assert(offsetof(BloodDCompDeviceVtbl, CreateAnimation) == 25u * sizeof(void *), "CreateAnimation slot");
_Static_assert(offsetof(BloodDCompDeviceVtbl, CheckDeviceState) == 26u * sizeof(void *), "CheckDeviceState slot");
_Static_assert(sizeof(BloodDCompDeviceVtbl) == 27u * sizeof(void *), "IDCompositionDeviceVtbl size");

static HRESULT STDMETHODCALLTYPE shim_QueryInterface(BloodDCompDevice *self, REFIID iid, void **out) {
    DeviceShim *shim = (DeviceShim *)self;
    if (!out) return E_POINTER;
    *out = NULL;
    if (IsEqualIID(iid, &IID_IUnknown_Shim) || IsEqualIID(iid, &IID_IDCompositionDevice_Shim)) {
        *out = self;
        InterlockedIncrement(&shim->refs);
        return S_OK;
    }
    return E_NOINTERFACE;
}

static ULONG STDMETHODCALLTYPE shim_AddRef(BloodDCompDevice *self) {
    DeviceShim *shim = (DeviceShim *)self;
    return (ULONG)InterlockedIncrement(&shim->refs);
}

static ULONG STDMETHODCALLTYPE shim_Release(BloodDCompDevice *self) {
    DeviceShim *shim = (DeviceShim *)self;
    LONG refs = InterlockedDecrement(&shim->refs);
    if (refs > 0) return (ULONG)refs;
    BloodDCompDevice *real = shim->real;
    shim->real = NULL;
    if (real) (void)real->lpVtbl->Release(real);
    HeapFree(GetProcessHeap(), 0u, shim);
    return 0;
}

static HRESULT STDMETHODCALLTYPE shim_Commit(BloodDCompDevice *self) {
    DeviceShim *shim = (DeviceShim *)self;
    return shim->real->lpVtbl->Commit(shim->real);
}

static HRESULT STDMETHODCALLTYPE shim_WaitForCommitCompletion(BloodDCompDevice *self) {
    DeviceShim *shim = (DeviceShim *)self;
    return shim->real->lpVtbl->WaitForCommitCompletion(shim->real);
}

static HRESULT STDMETHODCALLTYPE shim_GetFrameStatistics(
    BloodDCompDevice *self, DCOMPOSITION_FRAME_STATISTICS *statistics) {
    DeviceShim *shim = (DeviceShim *)self;
    return shim->real->lpVtbl->GetFrameStatistics(shim->real, statistics);
}

static HRESULT STDMETHODCALLTYPE shim_CreateTargetForHwnd(
    BloodDCompDevice *self, HWND hwnd, BOOL topmost, IDCompositionTarget **target) {
    DeviceShim *shim = (DeviceShim *)self;
    (void)topmost;
    return shim->real->lpVtbl->CreateTargetForHwnd(shim->real, hwnd, FALSE, target);
}

static HRESULT STDMETHODCALLTYPE shim_CreateVisual(
    BloodDCompDevice *self, IDCompositionVisual **visual) {
    DeviceShim *shim = (DeviceShim *)self;
    return shim->real->lpVtbl->CreateVisual(shim->real, visual);
}

static HRESULT STDMETHODCALLTYPE shim_CreateSurface(
    BloodDCompDevice *self, UINT width, UINT height, DXGI_FORMAT pixelFormat,
    DXGI_ALPHA_MODE alphaMode, IDCompositionSurface **surface) {
    DeviceShim *shim = (DeviceShim *)self;
    return shim->real->lpVtbl->CreateSurface(
        shim->real, width, height, pixelFormat, alphaMode, surface);
}

static HRESULT STDMETHODCALLTYPE shim_CreateVirtualSurface(
    BloodDCompDevice *self, UINT initialWidth, UINT initialHeight, DXGI_FORMAT pixelFormat,
    DXGI_ALPHA_MODE alphaMode, IDCompositionVirtualSurface **virtualSurface) {
    DeviceShim *shim = (DeviceShim *)self;
    return shim->real->lpVtbl->CreateVirtualSurface(
        shim->real, initialWidth, initialHeight, pixelFormat, alphaMode, virtualSurface);
}

static HRESULT STDMETHODCALLTYPE shim_CreateSurfaceFromHandle(
    BloodDCompDevice *self, HANDLE handle, IUnknown **surface) {
    DeviceShim *shim = (DeviceShim *)self;
    return shim->real->lpVtbl->CreateSurfaceFromHandle(shim->real, handle, surface);
}

static HRESULT STDMETHODCALLTYPE shim_CreateSurfaceFromHwnd(
    BloodDCompDevice *self, HWND hwnd, IUnknown **surface) {
    DeviceShim *shim = (DeviceShim *)self;
    return shim->real->lpVtbl->CreateSurfaceFromHwnd(shim->real, hwnd, surface);
}

static HRESULT STDMETHODCALLTYPE shim_CreateTranslateTransform(
    BloodDCompDevice *self, IDCompositionTranslateTransform **translateTransform) {
    DeviceShim *shim = (DeviceShim *)self;
    return shim->real->lpVtbl->CreateTranslateTransform(shim->real, translateTransform);
}

static HRESULT STDMETHODCALLTYPE shim_CreateScaleTransform(
    BloodDCompDevice *self, IDCompositionScaleTransform **scaleTransform) {
    DeviceShim *shim = (DeviceShim *)self;
    return shim->real->lpVtbl->CreateScaleTransform(shim->real, scaleTransform);
}

static HRESULT STDMETHODCALLTYPE shim_CreateRotateTransform(
    BloodDCompDevice *self, IDCompositionRotateTransform **rotateTransform) {
    DeviceShim *shim = (DeviceShim *)self;
    return shim->real->lpVtbl->CreateRotateTransform(shim->real, rotateTransform);
}

static HRESULT STDMETHODCALLTYPE shim_CreateSkewTransform(
    BloodDCompDevice *self, IDCompositionSkewTransform **skewTransform) {
    DeviceShim *shim = (DeviceShim *)self;
    return shim->real->lpVtbl->CreateSkewTransform(shim->real, skewTransform);
}

static HRESULT STDMETHODCALLTYPE shim_CreateMatrixTransform(
    BloodDCompDevice *self, IDCompositionMatrixTransform **matrixTransform) {
    DeviceShim *shim = (DeviceShim *)self;
    return shim->real->lpVtbl->CreateMatrixTransform(shim->real, matrixTransform);
}

static HRESULT STDMETHODCALLTYPE shim_CreateTransformGroup(
    BloodDCompDevice *self, IDCompositionTransform **transforms, UINT elements,
    IDCompositionTransform **transformGroup) {
    DeviceShim *shim = (DeviceShim *)self;
    return shim->real->lpVtbl->CreateTransformGroup(
        shim->real, transforms, elements, transformGroup);
}

static HRESULT STDMETHODCALLTYPE shim_CreateTranslateTransform3D(
    BloodDCompDevice *self, IDCompositionTranslateTransform3D **translateTransform3D) {
    DeviceShim *shim = (DeviceShim *)self;
    return shim->real->lpVtbl->CreateTranslateTransform3D(shim->real, translateTransform3D);
}

static HRESULT STDMETHODCALLTYPE shim_CreateScaleTransform3D(
    BloodDCompDevice *self, IDCompositionScaleTransform3D **scaleTransform3D) {
    DeviceShim *shim = (DeviceShim *)self;
    return shim->real->lpVtbl->CreateScaleTransform3D(shim->real, scaleTransform3D);
}

static HRESULT STDMETHODCALLTYPE shim_CreateRotateTransform3D(
    BloodDCompDevice *self, IDCompositionRotateTransform3D **rotateTransform3D) {
    DeviceShim *shim = (DeviceShim *)self;
    return shim->real->lpVtbl->CreateRotateTransform3D(shim->real, rotateTransform3D);
}

static HRESULT STDMETHODCALLTYPE shim_CreateMatrixTransform3D(
    BloodDCompDevice *self, IDCompositionMatrixTransform3D **matrixTransform3D) {
    DeviceShim *shim = (DeviceShim *)self;
    return shim->real->lpVtbl->CreateMatrixTransform3D(shim->real, matrixTransform3D);
}

static HRESULT STDMETHODCALLTYPE shim_CreateTransform3DGroup(
    BloodDCompDevice *self, IDCompositionTransform3D **transforms3D, UINT elements,
    IDCompositionTransform3D **transform3DGroup) {
    DeviceShim *shim = (DeviceShim *)self;
    return shim->real->lpVtbl->CreateTransform3DGroup(
        shim->real, transforms3D, elements, transform3DGroup);
}

static HRESULT STDMETHODCALLTYPE shim_CreateEffectGroup(
    BloodDCompDevice *self, IDCompositionEffectGroup **effectGroup) {
    DeviceShim *shim = (DeviceShim *)self;
    return shim->real->lpVtbl->CreateEffectGroup(shim->real, effectGroup);
}

static HRESULT STDMETHODCALLTYPE shim_CreateRectangleClip(
    BloodDCompDevice *self, IDCompositionRectangleClip **clip) {
    DeviceShim *shim = (DeviceShim *)self;
    return shim->real->lpVtbl->CreateRectangleClip(shim->real, clip);
}

static HRESULT STDMETHODCALLTYPE shim_CreateAnimation(
    BloodDCompDevice *self, IDCompositionAnimation **animation) {
    DeviceShim *shim = (DeviceShim *)self;
    return shim->real->lpVtbl->CreateAnimation(shim->real, animation);
}

static HRESULT STDMETHODCALLTYPE shim_CheckDeviceState(
    BloodDCompDevice *self, BOOL *pfValid) {
    DeviceShim *shim = (DeviceShim *)self;
    return shim->real->lpVtbl->CheckDeviceState(shim->real, pfValid);
}

static const BloodDCompDeviceVtbl g_shim_vtbl = {
    shim_QueryInterface,
    shim_AddRef,
    shim_Release,
    shim_Commit,
    shim_WaitForCommitCompletion,
    shim_GetFrameStatistics,
    shim_CreateTargetForHwnd,
    shim_CreateVisual,
    shim_CreateSurface,
    shim_CreateVirtualSurface,
    shim_CreateSurfaceFromHandle,
    shim_CreateSurfaceFromHwnd,
    shim_CreateTranslateTransform,
    shim_CreateScaleTransform,
    shim_CreateRotateTransform,
    shim_CreateSkewTransform,
    shim_CreateMatrixTransform,
    shim_CreateTransformGroup,
    shim_CreateTranslateTransform3D,
    shim_CreateScaleTransform3D,
    shim_CreateRotateTransform3D,
    shim_CreateMatrixTransform3D,
    shim_CreateTransform3DGroup,
    shim_CreateEffectGroup,
    shim_CreateRectangleClip,
    shim_CreateAnimation,
    shim_CheckDeviceState,
};

typedef HRESULT (STDMETHODCALLTYPE *DCompositionCreateDeviceFn)(IDXGIDevice *, REFIID, void **);

typedef struct DCompApi {
    HMODULE module;
    DCompositionCreateDeviceFn create;
    DWORD error;
} DCompApi;

static INIT_ONCE g_dcomp_once = INIT_ONCE_STATIC_INIT;
static DCompApi g_dcomp_api = { NULL, NULL, 0u };

static BOOL CALLBACK load_dcomp_api(PINIT_ONCE once, PVOID param, PVOID *context) {
    (void)once;
    (void)param;
    (void)context;
    HMODULE module = LoadLibraryExW(L"dcomp.dll", NULL, LOAD_LIBRARY_SEARCH_SYSTEM32);
    if (!module) {
        DWORD error = GetLastError();
        g_dcomp_api.error = error ? error : ERROR_MOD_NOT_FOUND;
        return FALSE;
    }
    DCompositionCreateDeviceFn create =
        (DCompositionCreateDeviceFn)(void *)GetProcAddress(module, "DCompositionCreateDevice");
    if (!create) {
        DWORD error = GetLastError();
        FreeLibrary(module);
        g_dcomp_api.error = error ? error : ERROR_PROC_NOT_FOUND;
        return FALSE;
    }
    // Keep dcomp.dll loaded for the lifetime of the process so the cached
    // function pointer stays valid.
    g_dcomp_api.module = module;
    g_dcomp_api.create = create;
    g_dcomp_api.error = 0u;
    return TRUE;
}

STDAPI DCompositionCreateDevice(IDXGIDevice *dxgiDevice, REFIID iid, void **device) {
    if (!device) return E_POINTER;
    *device = NULL;

    if (!InitOnceExecuteOnce(&g_dcomp_once, load_dcomp_api, NULL, NULL)) {
        DWORD error = g_dcomp_api.error;
        return HRESULT_FROM_WIN32(error ? error : ERROR_DLL_INIT_FAILED);
    }
    if (!g_dcomp_api.create) {
        return HRESULT_FROM_WIN32(ERROR_PROC_NOT_FOUND);
    }

    void *raw = NULL;
    HRESULT hr = g_dcomp_api.create(dxgiDevice, iid, &raw);
    if (FAILED(hr)) {
        if (raw) (void)((IUnknown *)raw)->lpVtbl->Release((IUnknown *)raw);
        return hr;
    }
    if (!raw) return E_UNEXPECTED;

    if (!IsEqualIID(iid, &IID_IDCompositionDevice_Shim)) {
        *device = raw;
        return S_OK;
    }

    DeviceShim *shim = (DeviceShim *)HeapAlloc(GetProcessHeap(), 0u, sizeof(DeviceShim));
    if (!shim) {
        (void)((IUnknown *)raw)->lpVtbl->Release((IUnknown *)raw);
        return E_OUTOFMEMORY;
    }
    shim->lpVtbl = &g_shim_vtbl;
    shim->refs = 1;
    shim->real = (BloodDCompDevice *)raw;
    *device = shim;
    return S_OK;
}
