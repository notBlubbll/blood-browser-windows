// The WebView is exclusively for the packaged DevTools frontend. The browser
// and its page workers are Blood processes. Never navigate this view to a page.
using System;
using System.Collections.Generic;
using System.Globalization;
using System.IO;
using System.Net.WebSockets;
using System.Runtime.InteropServices;
using System.Text;
using System.Threading;
using System.Threading.Tasks;
using System.Windows.Forms;
using Microsoft.Web.WebView2.Core;
using Microsoft.Web.WebView2.WinForms;

static class Native {
    public const int GWL_STYLE = -16;
    public const int GWL_EXSTYLE = -20;
    public const uint WS_CHILD = 0x40000000;
    public const uint WS_CLIPCHILDREN = 0x02000000;
    public const uint WS_CLIPSIBLINGS = 0x04000000;
    public const uint WS_POPUP = 0x80000000;
    public const uint WS_CAPTION = 0x00C00000;
    public const uint WS_THICKFRAME = 0x00040000;
    public const uint WS_MINIMIZEBOX = 0x00020000;
    public const uint WS_MAXIMIZEBOX = 0x00010000;
    public const uint WS_SYSMENU = 0x00080000;
    public const uint WS_DLGFRAME = 0x00400000;
    public const uint WS_BORDER = 0x00800000;
    public const uint WS_EX_DLGMODALFRAME = 0x00000001;
    public const uint WS_EX_TOPMOST = 0x00000008;
    public const uint WS_EX_WINDOWEDGE = 0x00000100;
    public const uint WS_EX_CLIENTEDGE = 0x00000200;
    public const uint WS_EX_STATICEDGE = 0x00020000;
    public const uint WS_EX_APPWINDOW = 0x00040000;
    public const uint SWP_NOSIZE = 0x0001;
    public const uint SWP_NOMOVE = 0x0002;
    public const uint SWP_NOZORDER = 0x0004;
    public const uint SWP_NOACTIVATE = 0x0010;
    public const uint SWP_FRAMECHANGED = 0x0020;
    public const uint SWP_NOOWNERZORDER = 0x0200;
    public const int SW_HIDE = 0;
    public const int WM_DESTROY = 0x0002;
    public const int WM_STYLECHANGED = 0x007D;
    public const int WM_DPICHANGED = 0x02E0;
    public const int WM_DPICHANGED_BEFOREPARENT = 0x02E2;
    public const int WM_DPICHANGED_AFTERPARENT = 0x02E3;

    [DllImport("user32.dll", SetLastError = true)]
    public static extern IntPtr SetParent(IntPtr child, IntPtr newParent);
    [DllImport("user32.dll")]
    public static extern IntPtr GetParent(IntPtr hwnd);
    [DllImport("user32.dll")]
    public static extern bool IsWindow(IntPtr hwnd);
    [DllImport("user32.dll", EntryPoint = "GetWindowLongPtrW", SetLastError = true)]
    public static extern IntPtr GetWindowLongPtr(IntPtr hwnd, int index);
    [DllImport("user32.dll", EntryPoint = "SetWindowLongPtrW", SetLastError = true)]
    public static extern IntPtr SetWindowLongPtr(IntPtr hwnd, int index, IntPtr value);
    [DllImport("user32.dll", SetLastError = true)]
    public static extern bool SetWindowPos(IntPtr hwnd, IntPtr after, int x, int y,
        int width, int height, uint flags);
    [DllImport("user32.dll")]
    public static extern bool ShowWindow(IntPtr hwnd, int command);
    [DllImport("user32.dll")]
    public static extern IntPtr SetFocus(IntPtr hwnd);
    [DllImport("user32.dll")]
    public static extern bool SetProcessDpiAwarenessContext(IntPtr value);
    [DllImport("user32.dll")]
    public static extern bool SetProcessDPIAware();
}

sealed class ConnectionInfo {
    public int Port;
    public string Target;
    public string Token;
    public IntPtr Parent;
    public int X;
    public int Y;
    public int Width;
    public int Height;
    public string Side;

    public static ConnectionInfo Parse(string line) {
        if (line == null) return null;
        string[] input = line.Split(new char[] { ' ', '\t' }, StringSplitOptions.RemoveEmptyEntries);
        if (input.Length != 9) return null;
        int port, x, y, width, height;
        ulong parent;
        if (!int.TryParse(input[0], NumberStyles.None, CultureInfo.InvariantCulture, out port) ||
            port < 1 || port > 65535) return null;
        if (input[1].Length == 0 || input[2].Length == 0) return null;
        if (!ulong.TryParse(input[3], NumberStyles.None, CultureInfo.InvariantCulture, out parent) ||
            parent == 0) return null;
        if (!int.TryParse(input[4], NumberStyles.AllowLeadingSign, CultureInfo.InvariantCulture, out x) ||
            !int.TryParse(input[5], NumberStyles.AllowLeadingSign, CultureInfo.InvariantCulture, out y) ||
            !int.TryParse(input[6], NumberStyles.AllowLeadingSign, CultureInfo.InvariantCulture, out width) ||
            !int.TryParse(input[7], NumberStyles.AllowLeadingSign, CultureInfo.InvariantCulture, out height))
            return null;
        string side = input[8];
        if (side != "right" && side != "bottom") return null;
        ConnectionInfo info = new ConnectionInfo();
        info.Port = port;
        info.Target = input[1];
        info.Token = input[2];
        info.Parent = new IntPtr(unchecked((long)parent));
        info.X = x;
        info.Y = y;
        info.Width = width;
        info.Height = height;
        info.Side = side;
        return info;
    }
}

sealed class EmbeddedContext : ApplicationContext {
    public EmbeddedContext(Inspector form) {
        form.FormClosed += delegate { ExitThread(); };
        form.BeginInvoke(new Action(form.Begin));
    }
}

sealed class Inspector : Form {
    const string Origin = "https://blood-devtools.invalid";
    const string Entry = Origin + "/devtools_app.html?can_dock=true";
    const uint StyleMask = Native.WS_POPUP | Native.WS_CAPTION | Native.WS_THICKFRAME |
        Native.WS_MINIMIZEBOX | Native.WS_MAXIMIZEBOX | Native.WS_SYSMENU |
        Native.WS_DLGFRAME | Native.WS_BORDER;
    const uint ExStyleMask = Native.WS_EX_APPWINDOW | Native.WS_EX_WINDOWEDGE |
        Native.WS_EX_CLIENTEDGE | Native.WS_EX_STATICEDGE |
        Native.WS_EX_DLGMODALFRAME | Native.WS_EX_TOPMOST;
    readonly WebView2 view = new WebView2();
    readonly ClientWebSocket socket = new ClientWebSocket();
    readonly CancellationTokenSource stop = new CancellationTokenSource();
    readonly SemaphoreSlim sending = new SemaphoreSlim(1);
    readonly object gate = new object();
    readonly Queue<string> pending = new Queue<string>();
    readonly Queue<string> queuedCommands = new Queue<string>();
    readonly Label status = new Label { Dock = DockStyle.Fill, TextAlign = System.Drawing.ContentAlignment.MiddleCenter,
        Text = "Connecting to Blood Browser..." };
    readonly IntPtr parentHwnd;
    readonly int initialX;
    readonly int initialY;
    readonly int initialWidth;
    readonly int initialHeight;
    readonly int port;
    readonly string target;
    string token;
    string side;
    int boundsX;
    int boundsY;
    int boundsWidth;
    int boundsHeight;
    System.Windows.Forms.Timer maintain;
    Thread parentWatch;
    bool attached;
    bool visibleWanted;
    bool frontendReady;
    volatile bool closing;
    volatile bool destroyed;
    bool listening;
    bool failed;

    public Inspector(ConnectionInfo info) {
        parentHwnd = info.Parent;
        port = info.Port;
        target = info.Target;
        token = info.Token;
        initialX = info.X;
        initialY = info.Y;
        initialWidth = info.Width;
        initialHeight = info.Height;
        side = info.Side;
        info.Token = null;
        info.Target = null;
        boundsX = initialX;
        boundsY = initialY;
        boundsWidth = initialWidth;
        boundsHeight = initialHeight;

        Text = "DevTools - Blood Browser";
        AutoScaleMode = AutoScaleMode.None;
        FormBorderStyle = FormBorderStyle.None;
        ShowInTaskbar = false;
        MaximizeBox = false;
        MinimizeBox = false;
        ControlBox = false;
        StartPosition = FormStartPosition.Manual;
        view.Dock = DockStyle.Fill;
        Controls.Add(view);
        Controls.Add(status);
        status.BringToFront();
        FormClosing += (s,e) => {
            closing = true;
            if (maintain != null) maintain.Stop();
            stop.Cancel();
            lock (gate) pending.Clear();
            queuedCommands.Clear();
            try { socket.Dispose(); } catch (Exception) { }
        };
    }

    static string ProfileFolder() {
        string testFolder = Environment.GetEnvironmentVariable("WEBVIEW2_USER_DATA_FOLDER");
        if (!string.IsNullOrEmpty(testFolder)) return Path.GetFullPath(testFolder);
        string localAppData = Environment.GetEnvironmentVariable("LOCALAPPDATA");
        if (!string.IsNullOrEmpty(localAppData)) {
            return Path.Combine(Path.GetFullPath(localAppData), "BloodDesktop", "DevTools");
        }
        return Path.Combine(Environment.GetFolderPath(Environment.SpecialFolder.LocalApplicationData),
            "BloodDesktop", "DevTools");
    }

    static void EnableDpiAwareness() {
        try {
            // Windows 10 1703+: per-monitor v2 matches Blood's PMv2 window so
            // SetParent across processes is accepted and coordinates are physical pixels.
            if (Native.SetProcessDpiAwarenessContext(new IntPtr(-4))) return;
        } catch (EntryPointNotFoundException) {
        } catch (DllNotFoundException) {
        }
        try { Native.SetProcessDPIAware(); } catch (Exception) { }
    }

    [STAThread]
    static int Main() {
        EnableDpiAwareness();
        Application.EnableVisualStyles();
        Application.SetCompatibleTextRenderingDefault(false);
        Console.InputEncoding = new UTF8Encoding(false);
        Console.OutputEncoding = new UTF8Encoding(false);
        // Credentials only cross the inherited stdin pipe, never the URL,
        // WebView JavaScript, process arguments or a local HTTP server.
        string line = Console.ReadLine();
        if (line == null) return 0;
        ConnectionInfo info = ConnectionInfo.Parse(line);
        line = null;
        if (info == null) return 1;
        if (!Native.IsWindow(info.Parent)) return 1;
        Inspector form = new Inspector(info);
        if (!form.Attach()) return 1;
        Application.Run(new EmbeddedContext(form));
        return 0;
    }

    public bool Attach() {
        IntPtr handle = Handle;
        if (handle == IntPtr.Zero || !attached) return false;
        parentWatch = new Thread(WatchParent);
        parentWatch.IsBackground = true;
        parentWatch.Start();
        return true;
    }

    bool PositiveBounds {
        get { return boundsWidth > 0 && boundsHeight > 0; }
    }

    protected override CreateParams CreateParams {
        get {
            CreateParams cp = base.CreateParams;
            // This HWND is always a borderless WS_CHILD of Blood's window.
            // Masking every caption/frame style keeps it from ever looking like
            // a top-level window, even for the instant before SetParent.
            uint style = unchecked((uint)cp.Style);
            style &= ~StyleMask;
            style |= Native.WS_CHILD | Native.WS_CLIPCHILDREN | Native.WS_CLIPSIBLINGS;
            cp.Style = unchecked((int)style);
            uint exStyle = unchecked((uint)cp.ExStyle);
            exStyle &= ~ExStyleMask;
            cp.ExStyle = unchecked((int)exStyle);
            return cp;
        }
    }

    protected override void OnHandleCreated(EventArgs e) {
        base.OnHandleCreated(e);
        attached = false;
        if (closing || !Native.IsWindow(parentHwnd)) return;
        IntPtr handle = Handle;
        ApplyWindowStyles(handle);
        Native.SetParent(handle, parentHwnd);
        if (Native.GetParent(handle) != parentHwnd) return;
        attached = true;
        ApplyWindowStyles(handle);
        // Force a non-client recalculation after the style/parent change.
        Native.SetWindowPos(handle, IntPtr.Zero, 0, 0, 0, 0,
            Native.SWP_NOMOVE | Native.SWP_NOSIZE | Native.SWP_NOZORDER |
            Native.SWP_NOACTIVATE | Native.SWP_FRAMECHANGED | Native.SWP_NOOWNERZORDER);
    }

    protected override void SetVisibleCore(bool value) {
        if (value && (!attached || closing || !visibleWanted || !PositiveBounds ||
                      !IsHandleCreated || !Native.IsWindow(parentHwnd) ||
                      Native.GetParent(Handle) != parentHwnd)) {
            // Never let WinForms show this Form unless it is already a child
            // of Blood's live window.
            base.SetVisibleCore(false);
            return;
        }
        base.SetVisibleCore(value);
        if (value) EnsureEmbedded();
    }

    protected override void OnTextChanged(EventArgs e) {
        base.OnTextChanged(e);
        EnsureEmbedded();
    }

    protected override void WndProc(ref Message m) {
        base.WndProc(ref m);
        if (closing) return;
        if (m.Msg == Native.WM_STYLECHANGED) {
            // Restore the borderless child style immediately if WinForms or
            // Windows tries to add a frame. The periodic check reattaches and
            // repairs the parent too, outside this window procedure.
            if (attached && IsHandleCreated) {
                if (ApplyWindowStyles(Handle)) {
                    Native.SetWindowPos(Handle, IntPtr.Zero, 0, 0, 0, 0,
                        Native.SWP_NOMOVE | Native.SWP_NOSIZE | Native.SWP_NOZORDER |
                        Native.SWP_NOACTIVATE | Native.SWP_FRAMECHANGED | Native.SWP_NOOWNERZORDER);
                }
            }
        } else if (m.Msg == Native.WM_DESTROY) {
            destroyed = true;
        } else if ((m.Msg == Native.WM_DPICHANGED ||
                    m.Msg == Native.WM_DPICHANGED_BEFOREPARENT ||
                    m.Msg == Native.WM_DPICHANGED_AFTERPARENT) &&
                   attached && IsHandleCreated) {
            // Keep Blood's physical-pixel rectangle authoritative after a
            // monitor DPI change instead of WinForms' scaled suggestion.
            ApplyNativeBounds();
            if (view.IsHandleCreated) view.Bounds = ClientRectangle;
            EnsureEmbedded();
        }
    }

    bool ApplyWindowStyles(IntPtr handle) {
        bool changed = false;
        uint style = unchecked((uint)Native.GetWindowLongPtr(handle, Native.GWL_STYLE).ToInt64());
        uint wanted = (style & ~StyleMask) |
            Native.WS_CHILD | Native.WS_CLIPCHILDREN | Native.WS_CLIPSIBLINGS;
        if (wanted != style) {
            Native.SetWindowLongPtr(handle, Native.GWL_STYLE, new IntPtr(unchecked((int)wanted)));
            changed = true;
        }
        uint exStyle = unchecked((uint)Native.GetWindowLongPtr(handle, Native.GWL_EXSTYLE).ToInt64());
        uint wantedEx = exStyle & ~ExStyleMask;
        if (wantedEx != exStyle) {
            Native.SetWindowLongPtr(handle, Native.GWL_EXSTYLE, new IntPtr(unchecked((int)wantedEx)));
            changed = true;
        }
        return changed;
    }

    bool EnsureEmbedded() {
        if (closing || IsDisposed || !IsHandleCreated) return false;
        IntPtr handle = Handle;
        if (!Native.IsWindow(parentHwnd)) return false;
        if (Native.GetParent(handle) != parentHwnd) {
            bool restore = visibleWanted && Visible;
            if (restore) base.SetVisibleCore(false);
            Native.SetParent(handle, parentHwnd);
            if (Native.GetParent(handle) != parentHwnd) {
                attached = false;
                return false;
            }
            attached = true;
            ApplyNativeBounds();
            if (restore) base.SetVisibleCore(true);
        }
        bool changed = ApplyWindowStyles(handle);
        if (changed) {
            Native.SetWindowPos(handle, IntPtr.Zero, 0, 0, 0, 0,
                Native.SWP_NOMOVE | Native.SWP_NOSIZE | Native.SWP_NOZORDER |
                Native.SWP_NOACTIVATE | Native.SWP_FRAMECHANGED | Native.SWP_NOOWNERZORDER);
        }
        return true;
    }

    void ApplyNativeBounds() {
        if (!IsHandleCreated || !PositiveBounds) return;
        Native.SetWindowPos(Handle, IntPtr.Zero, boundsX, boundsY, boundsWidth, boundsHeight,
            Native.SWP_NOZORDER | Native.SWP_NOACTIVATE | Native.SWP_NOOWNERZORDER);
    }

    void ShowEmbedded() {
        if (closing || !attached || !PositiveBounds) return;
        visibleWanted = true;
        if (!EnsureEmbedded()) return;
        ApplyNativeBounds();
        if (!Visible) Show();
        ApplyNativeBounds();
        EnsureEmbedded();
        if (view.IsHandleCreated) view.Bounds = ClientRectangle;
    }

    void HideEmbedded() {
        visibleWanted = false;
        if (Visible) {
            Hide();
        } else if (IsHandleCreated) {
            Native.ShowWindow(Handle, Native.SW_HIDE);
        }
        EnsureEmbedded();
    }

    void ApplyBounds(int x, int y, int width, int height) {
        boundsX = x;
        boundsY = y;
        boundsWidth = width;
        boundsHeight = height;
        if (width <= 0 || height <= 0) {
            HideEmbedded();
            return;
        }
        ShowEmbedded();
    }

    void FocusView() {
        if (closing || failed) return;
        if (!PositiveBounds) return;
        if (!Visible) ShowEmbedded();
        if (!Visible) return;
        EnsureEmbedded();
        view.BringToFront();
        if (!view.Focus() && view.IsHandleCreated) {
            Native.SetFocus(view.Handle);
        }
    }

    void Maintain() {
        if (closing || destroyed) return;
        if (!Native.IsWindow(parentHwnd)) return;
        EnsureEmbedded();
        if (visibleWanted && PositiveBounds) {
            if (!Visible) ShowEmbedded();
        } else if (Visible) {
            Hide();
        }
    }

    void WatchParent() {
        while (true) {
            Thread.Sleep(150);
            if (closing) return;
            if (destroyed) {
                Environment.Exit(0);
                return;
            }
            if (Native.IsWindow(parentHwnd)) continue;
            // Blood's window is gone. Try one graceful UI close, then make
            // sure no orphan inspector process survives its parent.
            try {
                if (!IsDisposed && IsHandleCreated) {
                    BeginInvoke(new Action(delegate { if (!IsDisposed) Close(); }));
                }
            } catch (Exception) { }
            for (int i = 0; i < 4 && !closing; i++) Thread.Sleep(100);
            Environment.Exit(0);
            return;
        }
    }

    public void Begin() {
        if (closing || destroyed || !attached) {
            Close();
            return;
        }
        maintain = new System.Windows.Forms.Timer { Interval = 250 };
        maintain.Tick += delegate { Maintain(); };
        maintain.Start();
        ApplyBounds(initialX, initialY, initialWidth, initialHeight);
        Start();
        Commands();
    }

    void Fail(Exception error) {
        lock (gate) {
            failed = true;
            pending.Clear();
        }
        queuedCommands.Clear();
        if (closing) return;
        status.Text = "DevTools could not connect. " + error.Message +
            "\nCheck the WebView2 Runtime and reopen DevTools.";
        status.BringToFront();
        EnsureEmbedded();
    }

    async void Start() {
        try {
            var uri = new Uri("ws://127.0.0.1:" + port + "/devtools/page/" +
                Uri.EscapeDataString(target));
            socket.Options.Proxy = null;
            socket.Options.SetRequestHeader("Authorization", "Bearer " + token);
            token = null;
            await socket.ConnectAsync(uri, stop.Token);
            string profile = ProfileFolder();
            var env = await CoreWebView2Environment.CreateAsync(null, profile);
            await view.EnsureCoreWebView2Async(env);
            if (closing) return;
            var web = view.CoreWebView2;
            web.Settings.AreDevToolsEnabled = false;
            web.Settings.AreHostObjectsAllowed = false;
            web.Settings.IsStatusBarEnabled = false;
            web.Settings.IsBuiltInErrorPageEnabled = false;
            web.SetVirtualHostNameToFolderMapping("blood-devtools.invalid",
                Path.Combine(AppDomain.CurrentDomain.BaseDirectory, "frontend"),
                CoreWebView2HostResourceAccessKind.Deny);
            web.NavigationStarting += (s,e) => { e.Cancel = e.Uri != Entry; };
            web.NewWindowRequested += (s,e) => { e.Handled = true; };
            web.PermissionRequested += (s,e) => { e.State = CoreWebView2PermissionState.Deny; };
            web.DownloadStarting += (s,e) => { e.Cancel = true; };
            web.WebMessageReceived += Message;
            web.ProcessFailed += (s,e) => Fail(new Exception("The tools renderer stopped."));
            web.NavigationCompleted += (s,e) => {
                EnsureEmbedded();
                if (!e.IsSuccess) Fail(new Exception(e.WebErrorStatus.ToString()));
            };
            EnsureEmbedded();
            web.Navigate(Entry);
            await Receive();
        } catch (Exception e) { Fail(e); }
    }

    void CommandsLoop() {
        try {
            while (!closing) {
                string command = Console.ReadLine();
                if (command == null) {
                    RunOnUi(new Action(Close));
                    return;
                }
                RunOnUi(delegate { HandleCommand(command); });
            }
        } catch (Exception e) {
            RunOnUi(delegate { Fail(e); });
        }
    }

    void Commands() {
        Task.Run((Action)CommandsLoop);
    }

    void RunOnUi(Action action) {
        if (closing || IsDisposed || !IsHandleCreated) return;
        try {
            BeginInvoke(action);
        } catch (InvalidOperationException) {
        }
    }

    void HandleCommand(string command) {
        if (closing) return;
        if (command == null) {
            Close();
            return;
        }
        if (command.StartsWith("bounds ", StringComparison.Ordinal)) {
            int x, y, width, height;
            if (ParseBounds(command, out x, out y, out width, out height)) {
                ApplyBounds(x, y, width, height);
            }
            return;
        }
        if (command == "close") {
            Close();
            return;
        }
        if (command == "focus") {
            FocusView();
            return;
        }
        if (command == "show") {
            if (PositiveBounds) ShowEmbedded();
            FocusView();
            return;
        }
        if (command == "console" || command.StartsWith("inspect ", StringComparison.Ordinal)) {
            FocusView();
        }
        if (closing || failed) return;
        if (frontendReady && view.CoreWebView2 != null) {
            view.CoreWebView2.PostWebMessageAsString("!" + command);
        } else {
            queuedCommands.Enqueue(command);
        }
    }

    static bool ParseBounds(string command, out int x, out int y, out int width, out int height) {
        x = y = width = height = 0;
        string[] parts = command.Split(new char[] { ' ', '\t' }, StringSplitOptions.RemoveEmptyEntries);
        if (parts.Length != 5 || parts[0] != "bounds") return false;
        return
            int.TryParse(parts[1], NumberStyles.AllowLeadingSign, CultureInfo.InvariantCulture, out x) &&
            int.TryParse(parts[2], NumberStyles.AllowLeadingSign, CultureInfo.InvariantCulture, out y) &&
            int.TryParse(parts[3], NumberStyles.AllowLeadingSign, CultureInfo.InvariantCulture, out width) &&
            int.TryParse(parts[4], NumberStyles.AllowLeadingSign, CultureInfo.InvariantCulture, out height);
    }

    void FlushCommands() {
        if (closing || failed || !frontendReady || view.CoreWebView2 == null) return;
        while (queuedCommands.Count > 0) {
            view.CoreWebView2.PostWebMessageAsString("!" + queuedCommands.Dequeue());
        }
    }

    async void Message(object sender, CoreWebView2WebMessageReceivedEventArgs args) {
        if (closing || args.Source != Entry) return;
        try {
            string value = args.TryGetWebMessageAsString();
            if (value == "!ready") {
                if (!frontendReady) {
                    frontendReady = true;
                    EnsureEmbedded();
                    view.CoreWebView2.PostWebMessageAsString("!side " + side);
                    FlushCommands();
                    view.BringToFront();
                    if (visibleWanted && PositiveBounds && Visible) {
                        if (!view.Focus() && view.IsHandleCreated) Native.SetFocus(view.Handle);
                    }
                }
            } else if (value == "!close") {
                BeginInvoke(new Action(Close));
            } else if (value.StartsWith("!error ", StringComparison.Ordinal)) {
                Fail(new Exception(value.Substring(7)));
            } else if (value.StartsWith("!title ", StringComparison.Ordinal)) {
                Text = "DevTools - " + value.Substring(7);
                EnsureEmbedded();
            } else if (value.StartsWith("!", StringComparison.Ordinal)) {
                if (value == "!dock right") side = "right";
                else if (value == "!dock bottom") side = "bottom";
                if (value.Length < 256 && value.IndexOf('\n') < 0 && value.IndexOf('\r') < 0)
                    Console.WriteLine(value);
            } else {
                MarkListening();
                byte[] bytes = Encoding.UTF8.GetBytes(value);
                await sending.WaitAsync(stop.Token);
                try {
                    await socket.SendAsync(new ArraySegment<byte>(bytes), WebSocketMessageType.Text, true, stop.Token);
                } finally { sending.Release(); }
            }
        } catch (Exception e) { Fail(e); }
    }

    void Deliver(string message) {
        lock (gate) {
            if (closing || failed) return;
            if (!listening) {
                pending.Enqueue(message);
                return;
            }
            view.CoreWebView2.PostWebMessageAsString(message);
        }
    }

    void MarkListening() {
        lock (gate) {
            if (listening || closing || failed) return;
            // The frontend has sent its first CDP request, so blood.js has
            // installed its message listener and queued events can be delivered.
            listening = true;
            while (pending.Count > 0) {
                view.CoreWebView2.PostWebMessageAsString(pending.Dequeue());
            }
        }
    }

    async Task Receive() {
        var buffer = new byte[65536];
        using (var packet = new MemoryStream()) {
            while (!closing) {
                var part = await socket.ReceiveAsync(new ArraySegment<byte>(buffer), stop.Token);
                if (part.MessageType == WebSocketMessageType.Close) { Close(); return; }
                if (packet.Length + part.Count > 64 * 1024 * 1024) throw new IOException("CDP message too large");
                packet.Write(buffer, 0, part.Count);
                if (part.EndOfMessage) {
                    string message = Encoding.UTF8.GetString(packet.GetBuffer(), 0, (int)packet.Length);
                    packet.SetLength(0);
                    Deliver(message);
                    await Task.Yield();
                }
            }
        }
    }
}
