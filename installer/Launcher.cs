using System;
using System.Collections.Generic;
using System.Diagnostics;
using System.Drawing;
using System.IO;
using System.Net;
using System.Net.Http;
using System.Text;
using System.Threading;
using System.Web.Script.Serialization;
using System.Windows.Forms;

namespace MeshPoolLauncher
{
    static class Program
    {
        private static Process _coordProc;
        private static Process _agentProc;
        private static HttpListener _webServer;
        private static Thread _webThread;
        private static volatile bool _running = true;
        private static readonly HttpClient _http = new HttpClient { Timeout = TimeSpan.FromSeconds(3) };
        private static string _installDir;
        private static string _webDir;
        private static string _role = "owner";
        private static string _coordinator = "http://127.0.0.1:9000";
        private static string _poolId = "local-pool";
        private static string _zoneId = "home";
        private static int _uiPort = 5173;
        private static int _agentPort = 8080;
        private static Mutex _mutex;

        [STAThread]
        static void Main(string[] args)
        {
            bool createdNew;
            _mutex = new Mutex(true, "MeshPool_Launcher_SingleInstance", out createdNew);
            if (!createdNew)
            {
                OpenUrl("http://127.0.0.1:5173");
                return;
            }

            Application.EnableVisualStyles();
            Application.SetCompatibleTextRenderingDefault(false);

            _installDir = AppDomain.CurrentDomain.BaseDirectory;
            _webDir = Path.Combine(_installDir, "web");
            LoadConfig();

            bool noBrowser = false;
            foreach (var a in args)
            {
                if (string.Equals(a, "--background", StringComparison.OrdinalIgnoreCase)) noBrowser = true;
            }

            StartBackendProcesses();
            StartStaticWebServer();

            var tray = BuildTrayIcon();
            if (!noBrowser)
            {
                ThreadPool.QueueUserWorkItem(_ =>
                {
                    Thread.Sleep(900);
                    OpenUrl("http://127.0.0.1:" + _uiPort);
                });
            }

            Application.ApplicationExit += (s, e) => Shutdown();
            Application.Run();
            tray.Visible = false;
            tray.Dispose();
        }

        private static void LoadConfig()
        {
            try
            {
                string cfgPath = Path.Combine(_installDir, "config.json");
                if (!File.Exists(cfgPath)) return;
                var ser = new JavaScriptSerializer();
                var dict = ser.Deserialize<Dictionary<string, object>>(File.ReadAllText(cfgPath));
                if (dict == null) return;
                if (dict.ContainsKey("role") && dict["role"] != null) _role = dict["role"].ToString();
                if (dict.ContainsKey("coordinator") && dict["coordinator"] != null) _coordinator = dict["coordinator"].ToString();
                if (dict.ContainsKey("pool_id") && dict["pool_id"] != null) _poolId = dict["pool_id"].ToString();
                if (dict.ContainsKey("zone_id") && dict["zone_id"] != null) _zoneId = dict["zone_id"].ToString();
            }
            catch { }
        }

        private static void StartBackendProcesses()
        {
            if (string.Equals(_role, "owner", StringComparison.OrdinalIgnoreCase)
                || string.Equals(_role, "both", StringComparison.OrdinalIgnoreCase))
            {
                string coordExe = Path.Combine(_installDir, "mesh-coordinator.exe");
                if (File.Exists(coordExe))
                {
                    string dataDir = Path.Combine(Environment.GetFolderPath(Environment.SpecialFolder.LocalApplicationData), "MeshPool");
                    Directory.CreateDirectory(dataDir);
                    string dbPath = Path.Combine(dataDir, "meshpool.db");
                    _coordProc = StartHidden(coordExe, "--listen 127.0.0.1:9000 --db \"" + dbPath + "\"");
                    Thread.Sleep(500);
                }
            }

            string agentExe = Path.Combine(_installDir, "mesh-agent.exe");
            if (File.Exists(agentExe))
            {
                string modeFlags = string.Equals(_role, "lab", StringComparison.OrdinalIgnoreCase)
                    ? "--lab-admin"
                    : "--allow-active-desktop";
                string args = string.Format(
                    "run --coordinator \"{0}\" --pool \"{1}\" --zone \"{2}\" --listen 127.0.0.1:{3} {4}",
                    _coordinator, _poolId, _zoneId, _agentPort, modeFlags
                );
                _agentProc = StartHidden(agentExe, args);
            }
        }

        private static Process StartHidden(string exe, string arguments)
        {
            try
            {
                var psi = new ProcessStartInfo
                {
                    FileName = exe,
                    Arguments = arguments,
                    WorkingDirectory = _installDir,
                    UseShellExecute = false,
                    CreateNoWindow = true,
                    WindowStyle = ProcessWindowStyle.Hidden
                };
                return Process.Start(psi);
            }
            catch
            {
                return null;
            }
        }

        private static void StartStaticWebServer()
        {
            if (!Directory.Exists(_webDir)) return;
            try
            {
                _webServer = new HttpListener();
                _webServer.Prefixes.Add("http://127.0.0.1:" + _uiPort + "/");
                _webServer.Start();
                _webThread = new Thread(ServeLoop) { IsBackground = true };
                _webThread.Start();
            }
            catch
            {
                _webServer = null;
            }
        }

        private static void ServeLoop()
        {
            while (_running && _webServer != null && _webServer.IsListening)
            {
                try
                {
                    var ctx = _webServer.GetContext();
                    ThreadPool.QueueUserWorkItem(_ => HandleRequest(ctx));
                }
                catch { break; }
            }
        }

        private static void HandleRequest(HttpListenerContext ctx)
        {
            try
            {
                string rel = ctx.Request.Url.AbsolutePath.TrimStart('/');
                if (string.IsNullOrEmpty(rel)) rel = "index.html";
                rel = rel.Replace('/', Path.DirectorySeparatorChar);
                string full = Path.GetFullPath(Path.Combine(_webDir, rel));
                if (!full.StartsWith(Path.GetFullPath(_webDir), StringComparison.OrdinalIgnoreCase) || !File.Exists(full))
                {
                    full = Path.Combine(_webDir, "index.html");
                }
                byte[] bytes = File.ReadAllBytes(full);
                ctx.Response.ContentType = GetContentType(full);
                ctx.Response.ContentLength64 = bytes.Length;
                ctx.Response.OutputStream.Write(bytes, 0, bytes.Length);
            }
            catch { }
            finally
            {
                try { ctx.Response.OutputStream.Close(); } catch { }
            }
        }

        private static string GetContentType(string path)
        {
            string ext = Path.GetExtension(path).ToLowerInvariant();
            if (ext == ".html") return "text/html; charset=utf-8";
            if (ext == ".js") return "application/javascript; charset=utf-8";
            if (ext == ".css") return "text/css; charset=utf-8";
            if (ext == ".json") return "application/json; charset=utf-8";
            if (ext == ".svg") return "image/svg+xml";
            if (ext == ".png") return "image/png";
            return "application/octet-stream";
        }

        private static NotifyIcon BuildTrayIcon()
        {
            var menu = new ContextMenuStrip();
            menu.Items.Add("Open MeshPool Dashboard", null, (s, e) => OpenUrl("http://127.0.0.1:" + _uiPort));
            menu.Items.Add("Open Phone / Browser Worker", null, (s, e) => OpenUrl("http://127.0.0.1:" + _uiPort + "/worker.html"));
            menu.Items.Add("Copy OpenAI /v1 URL", null, (s, e) => Clipboard.SetText("http://127.0.0.1:" + _agentPort + "/v1"));
            menu.Items.Add(new ToolStripSeparator());
            menu.Items.Add("Snooze / Kill Switch (<1s)", null, (s, e) => PostLocal("/local/snooze"));
            menu.Items.Add("Resume Node", null, (s, e) => PostLocal("/local/resume"));
            menu.Items.Add(new ToolStripSeparator());
            menu.Items.Add("Open Manual", null, (s, e) =>
            {
                string manual = Path.Combine(_installDir, "docs", "MANUAL.md");
                if (File.Exists(manual)) Process.Start(new ProcessStartInfo(manual) { UseShellExecute = true });
            });
            menu.Items.Add("Quit MeshPool", null, (s, e) => Application.Exit());

            Icon appIcon = SystemIcons.Application;
            try { appIcon = Icon.ExtractAssociatedIcon(Application.ExecutablePath) ?? SystemIcons.Application; } catch { }
            var icon = new NotifyIcon
            {
                Icon = appIcon,
                Text = "MeshPool (" + _role + " • http://localhost:" + _agentPort + "/v1)",
                ContextMenuStrip = menu,
                Visible = true
            };
            icon.DoubleClick += (s, e) => OpenUrl("http://127.0.0.1:" + _uiPort);
            return icon;
        }

        private static void PostLocal(string path)
        {
            ThreadPool.QueueUserWorkItem(_ =>
            {
                try { _http.PostAsync("http://127.0.0.1:" + _agentPort + path, new StringContent("", Encoding.UTF8, "application/json")).Wait(); }
                catch { }
            });
        }

        private static void OpenUrl(string url)
        {
            try { Process.Start(new ProcessStartInfo(url) { UseShellExecute = true }); } catch { }
        }

        private static void Shutdown()
        {
            _running = false;
            try { if (_webServer != null) _webServer.Stop(); } catch { }
            KillSafe(_agentProc);
            KillSafe(_coordProc);
            try { if (_mutex != null) _mutex.ReleaseMutex(); } catch { }
        }

        private static void KillSafe(Process p)
        {
            try { if (p != null && !p.HasExited) p.Kill(); } catch { }
        }
    }
}
