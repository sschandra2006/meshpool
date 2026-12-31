using System;
using System.Collections.Generic;
using System.Diagnostics;
using System.Drawing;
using System.IO;
using System.IO.Compression;
using System.Reflection;
using System.Threading;
using System.Web.Script.Serialization;
using System.Windows.Forms;
using Microsoft.Win32;

namespace MeshPoolSetup
{
    public class SetupForm : Form
    {
        private int _step = 0;
        private Panel _contentHost;
        private Label _lblTitle;
        private Label _lblSubtitle;
        private Button _btnBack;
        private Button _btnNext;
        private Button _btnCancel;

        // Wizard options
        private CheckBox _chkAccept;
        private RadioButton _rbOwner;
        private RadioButton _rbFriend;
        private RadioButton _rbLab;
        private TextBox _txtCoord;
        private TextBox _txtPool;
        private TextBox _txtZone;
        private TextBox _txtDir;
        private CheckBox _chkDesktop;
        private CheckBox _chkStartMenu;
        private CheckBox _chkAutoStart;
        private CheckBox _chkProfile;
        private CheckBox _chkLaunchNow;
        private ProgressBar _progress;
        private TextBox _txtLog;
        private Label _lblFinishInfo;

        private string _profileSummary = "Hardware profile skipped.";
        private bool _installing = false;
        private bool _installDone = false;

        public SetupForm()
        {
            Text = "MeshPool Setup Wizard";
            Size = new Size(720, 500);
            FormBorderStyle = FormBorderStyle.FixedDialog;
            MaximizeBox = false;
            StartPosition = FormStartPosition.CenterScreen;
            BackColor = Color.White;
            Font = new Font("Segoe UI", 9.5f);

            // Branded left sidebar (classic Brother / official driver installer layout)
            var sidebar = new Panel
            {
                Dock = DockStyle.Left,
                Width = 200,
                BackColor = Color.FromArgb(11, 20, 38)
            };
            var brandName = new Label
            {
                Text = "MeshPool",
                ForeColor = Color.FromArgb(56, 189, 248),
                Font = new Font("Segoe UI", 20f, FontStyle.Bold),
                Location = new Point(22, 28),
                AutoSize = true
            };
            var brandTag = new Label
            {
                Text = "Distributed AI &\nCompute Pool\n\nVersion 0.1.0\n\nSetup Wizard\nNext \u2192 Install \u2192 Done",
                ForeColor = Color.FromArgb(180, 198, 224),
                Font = new Font("Segoe UI", 9.5f),
                Location = new Point(24, 76),
                Size = new Size(158, 220)
            };
            var sideFoot = new Label
            {
                Text = "No Admin Required\nPer-User Safe Install\nKill Switch Built In",
                ForeColor = Color.FromArgb(110, 138, 175),
                Font = new Font("Segoe UI", 8.5f),
                Location = new Point(24, 375),
                Size = new Size(158, 60)
            };
            sidebar.Controls.Add(brandName);
            sidebar.Controls.Add(brandTag);
            sidebar.Controls.Add(sideFoot);

            // Header bar
            var header = new Panel
            {
                Location = new Point(200, 0),
                Size = new Size(506, 70),
                BackColor = Color.FromArgb(245, 248, 252)
            };
            _lblTitle = new Label
            {
                Location = new Point(22, 12),
                Size = new Size(462, 26),
                Font = new Font("Segoe UI", 13f, FontStyle.Bold),
                ForeColor = Color.FromArgb(15, 23, 42)
            };
            _lblSubtitle = new Label
            {
                Location = new Point(22, 40),
                Size = new Size(462, 22),
                Font = new Font("Segoe UI", 9f),
                ForeColor = Color.FromArgb(71, 85, 105)
            };
            header.Controls.Add(_lblTitle);
            header.Controls.Add(_lblSubtitle);

            var topLine = new Panel { Location = new Point(200, 70), Size = new Size(506, 1), BackColor = Color.FromArgb(220, 228, 238) };

            _contentHost = new Panel
            {
                Location = new Point(200, 71),
                Size = new Size(506, 330),
                BackColor = Color.White
            };

            var botLine = new Panel { Location = new Point(200, 401), Size = new Size(506, 1), BackColor = Color.FromArgb(220, 228, 238) };
            var footer = new Panel { Location = new Point(200, 402), Size = new Size(506, 60), BackColor = Color.FromArgb(248, 250, 252) };

            _btnBack = new Button { Text = "< Back", Location = new Point(218, 15), Size = new Size(86, 30), FlatStyle = FlatStyle.System };
            _btnNext = new Button { Text = "Next >", Location = new Point(312, 15), Size = new Size(92, 30), FlatStyle = FlatStyle.System };
            _btnCancel = new Button { Text = "Cancel", Location = new Point(412, 15), Size = new Size(80, 30), FlatStyle = FlatStyle.System };

            _btnBack.Click += (s, e) => { if (_step > 0 && !_installing) ShowStep(_step - 1); };
            _btnNext.Click += OnNextClick;
            _btnCancel.Click += (s, e) =>
            {
                if (_installing) return;
                if (_installDone || MessageBox.Show("Exit MeshPool Setup?", "Confirm Exit", MessageBoxButtons.YesNo, MessageBoxIcon.Question) == DialogResult.Yes)
                    Close();
            };

            footer.Controls.Add(_btnBack);
            footer.Controls.Add(_btnNext);
            footer.Controls.Add(_btnCancel);

            Controls.Add(footer);
            Controls.Add(botLine);
            Controls.Add(_contentHost);
            Controls.Add(topLine);
            Controls.Add(header);
            Controls.Add(sidebar);

            InitSharedControls();
            ShowStep(0);
        }

        private void InitSharedControls()
        {
            _chkAccept = new CheckBox
            {
                Text = "I accept the Apache 2.0 license and agree to use Lab Admin Mode only with written IT approval.",
                Location = new Point(24, 275),
                Size = new Size(458, 38)
            };
            _chkAccept.CheckedChanged += (s, e) => { if (_step == 1) _btnNext.Enabled = _chkAccept.Checked; };

            _rbOwner = new RadioButton { Text = "Owner / Host PC  (Coordinator + Agent + Dashboard UI)", Location = new Point(24, 22), Size = new Size(458, 24), Checked = true, Font = new Font("Segoe UI", 9.5f, FontStyle.Bold) };
            _rbFriend = new RadioButton { Text = "Friend Laptop / Contributor  (Agent + Dashboard UI)", Location = new Point(24, 70), Size = new Size(458, 24), Font = new Font("Segoe UI", 9.5f, FontStyle.Bold) };
            _rbLab = new RadioButton { Text = "College Lab PC  (Lab Admin Mode: 21:00–07:00, idle/AC only)", Location = new Point(24, 118), Size = new Size(458, 24), Font = new Font("Segoe UI", 9.5f, FontStyle.Bold) };

            _txtCoord = new TextBox { Text = "http://127.0.0.1:9000", Location = new Point(150, 190), Size = new Size(320, 25) };
            _txtPool = new TextBox { Text = "local-pool", Location = new Point(150, 226), Size = new Size(320, 25) };
            _txtZone = new TextBox { Text = "home", Location = new Point(150, 262), Size = new Size(320, 25) };

            _rbLab.CheckedChanged += (s, e) => { if (_rbLab.Checked && _txtZone.Text == "home") _txtZone.Text = "lab-cs1"; };

            string defDir = Path.Combine(Environment.GetFolderPath(Environment.SpecialFolder.LocalApplicationData), "Programs", "MeshPool");
            _txtDir = new TextBox { Text = defDir, Location = new Point(24, 48), Size = new Size(368, 25) };
            _chkDesktop = new CheckBox { Text = "Create Desktop shortcut (MeshPool)", Location = new Point(24, 108), Size = new Size(420, 24), Checked = true };
            _chkStartMenu = new CheckBox { Text = "Create Start Menu shortcut (MeshPool)", Location = new Point(24, 138), Size = new Size(420, 24), Checked = true };
            _chkProfile = new CheckBox { Text = "Run silent hardware profiler check (CPU / GPU / VRAM / Tier)", Location = new Point(24, 168), Size = new Size(450, 24), Checked = true };
            _chkAutoStart = new CheckBox { Text = "Start MeshPool automatically when I sign in to Windows", Location = new Point(24, 198), Size = new Size(450, 24), Checked = false };
            _chkLaunchNow = new CheckBox { Text = "Launch MeshPool Dashboard & System Tray right now", Location = new Point(24, 245), Size = new Size(450, 24), Checked = true };

            _progress = new ProgressBar { Location = new Point(24, 30), Size = new Size(456, 24), Minimum = 0, Maximum = 100 };
            _txtLog = new TextBox { Location = new Point(24, 68), Size = new Size(456, 232), Multiline = true, ReadOnly = true, ScrollBars = ScrollBars.Vertical, Font = new Font("Consolas", 8.5f), BackColor = Color.FromArgb(15, 23, 42), ForeColor = Color.FromArgb(203, 213, 225) };
            _lblFinishInfo = new Label { Location = new Point(24, 22), Size = new Size(456, 210), Font = new Font("Segoe UI", 9.5f) };
        }

        private string SelectedRole()
        {
            if (_rbLab.Checked) return "lab";
            if (_rbFriend.Checked) return "friend";
            return "owner";
        }

        private void ShowStep(int step)
        {
            _step = step;
            _contentHost.Controls.Clear();
            _btnBack.Visible = step > 0 && step < 5;
            _btnCancel.Enabled = !_installing;

            if (step == 0)
            {
                _lblTitle.Text = "Welcome to MeshPool Setup";
                _lblSubtitle.Text = "Install MeshPool in a few easy clicks — just like a device driver.";
                _btnNext.Text = "Next >";
                _btnNext.Enabled = true;

                var body = new Label
                {
                    Location = new Point(24, 22),
                    Size = new Size(456, 270),
                    Text = "This wizard will install MeshPool on your computer and configure:\n\n" +
                           "  \u2022  MeshPool Node Agent (mesh-agent.exe)\n" +
                           "  \u2022  MeshPool Control Plane (mesh-coordinator.exe)\n" +
                           "  \u2022  Local Dashboard UI & Phone/Browser Worker (/worker.html)\n" +
                           "  \u2022  System Tray Launcher with instant Kill Switch (<1s)\n" +
                           "  \u2022  Local OpenAI-compatible API at http://localhost:8080/v1\n\n" +
                           "No Node.js, Python, or administrator password is required.\n\n" +
                           "Click Next to continue."
                };
                _contentHost.Controls.Add(body);
            }
            else if (step == 1)
            {
                _lblTitle.Text = "License & Safety Agreement";
                _lblSubtitle.Text = "Please review the ownership and campus policy terms.";
                _btnNext.Text = "Next >";
                _btnNext.Enabled = _chkAccept.Checked;

                var terms = new TextBox
                {
                    Location = new Point(24, 18),
                    Size = new Size(456, 245),
                    Multiline = true,
                    ReadOnly = true,
                    ScrollBars = ScrollBars.Vertical,
                    Text = "MeshPool — Apache License 2.0\r\n\r\n" +
                           "1. OWNER ALWAYS WINS\r\n" +
                           "   Local guardrails (idle-only, AC power, battery floor, temperature cap,\r\n" +
                           "   quiet hours, and instant Kill Switch) always preempt remote tasks.\r\n\r\n" +
                           "2. SECURITY GUARANTEES\r\n" +
                           "   - Zero inbound ports required (outbound-only TLS/WSS relay option).\r\n" +
                           "   - Internal RPC endpoints bind strictly to 127.0.0.1.\r\n" +
                           "   - Allowlisted typed runners only (no arbitrary remote shell execution).\r\n" +
                           "   - Client-side AES-256-GCM + Reed-Solomon k-of-n vault encryption.\r\n\r\n" +
                           "3. COLLEGE / CORPORATE LAB POLICY\r\n" +
                           "   Only install MeshPool on shared lab PCs with explicit written permission\r\n" +
                           "   from the lab administrator or IT department. Use Lab Admin Mode."
                };
                _contentHost.Controls.Add(terms);
                _contentHost.Controls.Add(_chkAccept);
            }
            else if (step == 2)
            {
                _lblTitle.Text = "Choose Setup Mode";
                _lblSubtitle.Text = "Select how this computer will participate in your pool.";
                _btnNext.Text = "Next >";
                _btnNext.Enabled = true;

                _contentHost.Controls.Add(_rbOwner);
                _contentHost.Controls.Add(new Label { Text = "Best for your main laptop/PC. Starts the coordinator, agent, and dashboard.", Location = new Point(44, 46), Size = new Size(420, 20), ForeColor = Color.Gray, Font = new Font("Segoe UI", 8.5f) });
                _contentHost.Controls.Add(_rbFriend);
                _contentHost.Controls.Add(new Label { Text = "Joins an existing pool hosted on a friend's PC or Tailscale IP.", Location = new Point(44, 94), Size = new Size(420, 20), ForeColor = Color.Gray, Font = new Font("Segoe UI", 8.5f) });
                _contentHost.Controls.Add(_rbLab);
                _contentHost.Controls.Add(new Label { Text = "Enforces strict off-hours schedule, idle-only, AC-only, and thermal caps.", Location = new Point(44, 142), Size = new Size(420, 20), ForeColor = Color.Gray, Font = new Font("Segoe UI", 8.5f) });

                _contentHost.Controls.Add(new Label { Text = "Coordinator URL:", Location = new Point(24, 193), Size = new Size(120, 22) });
                _contentHost.Controls.Add(_txtCoord);
                _contentHost.Controls.Add(new Label { Text = "Pool ID:", Location = new Point(24, 229), Size = new Size(120, 22) });
                _contentHost.Controls.Add(_txtPool);
                _contentHost.Controls.Add(new Label { Text = "LAN Zone ID:", Location = new Point(24, 265), Size = new Size(120, 22) });
                _contentHost.Controls.Add(_txtZone);
            }
            else if (step == 3)
            {
                _lblTitle.Text = "Install Location & Shortcuts";
                _lblSubtitle.Text = "Choose where to install MeshPool and configure startup options.";
                _btnNext.Text = "Next >";
                _btnNext.Enabled = true;

                _contentHost.Controls.Add(new Label { Text = "Destination Folder:", Location = new Point(24, 24), Size = new Size(200, 20) });
                _contentHost.Controls.Add(_txtDir);
                var btnBrowse = new Button { Text = "Browse...", Location = new Point(400, 47), Size = new Size(80, 27), FlatStyle = FlatStyle.System };
                btnBrowse.Click += (s, e) =>
                {
                    using (var fbd = new FolderBrowserDialog { SelectedPath = _txtDir.Text })
                    {
                        if (fbd.ShowDialog() == DialogResult.OK) _txtDir.Text = fbd.SelectedPath;
                    }
                };
                _contentHost.Controls.Add(btnBrowse);
                _contentHost.Controls.Add(_chkDesktop);
                _contentHost.Controls.Add(_chkStartMenu);
                _contentHost.Controls.Add(_chkProfile);
                _contentHost.Controls.Add(_chkAutoStart);
            }
            else if (step == 4)
            {
                _lblTitle.Text = "Ready to Install";
                _lblSubtitle.Text = "Review your settings and click Install to begin.";
                _btnNext.Text = "Install";
                _btnNext.Enabled = true;

                var summary = new Label
                {
                    Location = new Point(24, 24),
                    Size = new Size(456, 260),
                    Font = new Font("Consolas", 9.2f),
                    Text = "Role:            " + SelectedRole().ToUpperInvariant() + "\n" +
                           "Install Folder:  " + _txtDir.Text + "\n" +
                           "Coordinator:     " + _txtCoord.Text + "\n" +
                           "Pool ID:         " + _txtPool.Text + "\n" +
                           "Zone ID:         " + _txtZone.Text + "\n" +
                           "Desktop Icon:    " + (_chkDesktop.Checked ? "Yes" : "No") + "\n" +
                           "Start Menu Icon: " + (_chkStartMenu.Checked ? "Yes" : "No") + "\n" +
                           "Auto-Start:      " + (_chkAutoStart.Checked ? "Yes" : "No") + "\n\n" +
                           "Click Install to extract files and configure MeshPool."
                };
                _contentHost.Controls.Add(summary);
            }
            else if (step == 5)
            {
                _lblTitle.Text = "Installing MeshPool...";
                _lblSubtitle.Text = "Please wait while Setup extracts and configures your device.";
                _btnNext.Enabled = false;
                _btnBack.Visible = false;
                _btnCancel.Enabled = false;
                _contentHost.Controls.Add(_progress);
                _contentHost.Controls.Add(_txtLog);
                StartInstallAsync();
            }
            else if (step == 6)
            {
                _lblTitle.Text = "MeshPool Setup Complete";
                _lblSubtitle.Text = "Everything is installed and ready to use.";
                _btnNext.Text = "Finish";
                _btnNext.Enabled = true;
                _btnBack.Visible = false;
                _btnCancel.Visible = false;
                _installDone = true;

                _lblFinishInfo.Text = "MeshPool has been installed to:\n" + _txtDir.Text + "\n\n" +
                                      "Local Dashboard:    http://127.0.0.1:5173\n" +
                                      "Phone Worker Page:  http://<YOUR_LAN_IP>:5173/worker.html\n" +
                                      "OpenAI /v1 API:     http://127.0.0.1:8080/v1\n\n" +
                                      _profileSummary + "\n\n" +
                                      "You can pause or kill tasks anytime from the System Tray icon.";
                _contentHost.Controls.Add(_lblFinishInfo);
                _contentHost.Controls.Add(_chkLaunchNow);
            }
        }

        private void OnNextClick(object sender, EventArgs e)
        {
            if (_step < 5)
            {
                ShowStep(_step + 1);
            }
            else if (_step == 6)
            {
                if (_chkLaunchNow.Checked)
                {
                    string launcher = Path.Combine(_txtDir.Text, "MeshPool-Launcher.exe");
                    if (File.Exists(launcher))
                    {
                        Process.Start(new ProcessStartInfo(launcher) { WorkingDirectory = _txtDir.Text, UseShellExecute = true });
                    }
                }
                Close();
            }
        }

        private void Log(string line, int pct)
        {
            if (InvokeRequired)
            {
                BeginInvoke(new Action(() => Log(line, pct)));
                return;
            }
            _txtLog.AppendText(line + "\r\n");
            _progress.Value = Math.Min(100, Math.Max(0, pct));
        }

        private void StartInstallAsync()
        {
            _installing = true;
            string dir = _txtDir.Text;
            string role = SelectedRole();
            string coord = _txtCoord.Text.Trim();
            string pool = _txtPool.Text.Trim();
            string zone = _txtZone.Text.Trim();
            bool desktop = _chkDesktop.Checked;
            bool startMenu = _chkStartMenu.Checked;
            bool runProfile = _chkProfile.Checked;
            bool autoStart = _chkAutoStart.Checked;

            ThreadPool.QueueUserWorkItem(_ =>
            {
                try
                {
                    InstallerCore.PerformInstall(dir, role, coord, pool, zone, desktop, startMenu, runProfile, autoStart, Log, out _profileSummary);
                    BeginInvoke(new Action(() =>
                    {
                        _installing = false;
                        ShowStep(6);
                    }));
                }
                catch (Exception ex)
                {
                    BeginInvoke(new Action(() =>
                    {
                        _installing = false;
                        _btnCancel.Enabled = true;
                        Log("ERROR: " + ex.Message, _progress.Value);
                        MessageBox.Show("Installation failed:\n" + ex.Message, "MeshPool Setup Error", MessageBoxButtons.OK, MessageBoxIcon.Error);
                    }));
                }
            });
        }
    }

    static class InstallerCore
    {
        public static void PerformInstall(
            string targetDir,
            string role,
            string coordinator,
            string poolId,
            string zoneId,
            bool desktopShortcut,
            bool startMenuShortcut,
            bool runProfile,
            bool autoStart,
            Action<string, int> log,
            out string profileSummary)
        {
            profileSummary = "Hardware profile skipped.";
            log("Creating install folder: " + targetDir, 10);
            Directory.CreateDirectory(targetDir);

            // Stop any previous running MeshPool binaries in the target folder cleanly
            foreach (var procName in new[] { "MeshPool-Launcher", "mesh-agent", "mesh-coordinator" })
            {
                foreach (var p in Process.GetProcessesByName(procName))
                {
                    try { p.Kill(); p.WaitForExit(1500); } catch { }
                }
            }

            log("Extracting embedded MeshPool binaries & Dashboard UI...", 30);
            var asm = Assembly.GetExecutingAssembly();
            using (var resStream = asm.GetManifestResourceStream("MeshPool.payload.zip"))
            {
                if (resStream == null)
                    throw new InvalidOperationException("Embedded MeshPool.payload.zip resource is missing.");
                string tmpZip = Path.Combine(Path.GetTempPath(), "meshpool_payload_" + Guid.NewGuid().ToString("N") + ".zip");
                using (var fs = File.Create(tmpZip))
                {
                    resStream.CopyTo(fs);
                }
                ExtractZipOverwrite(tmpZip, targetDir);
                try { File.Delete(tmpZip); } catch { }
            }

            log("Writing device configuration (config.json)...", 55);
            var ser = new JavaScriptSerializer();
            var cfg = new Dictionary<string, object>
            {
                { "role", role },
                { "coordinator", coordinator },
                { "pool_id", poolId },
                { "zone_id", zoneId },
                { "installed_at", DateTime.UtcNow.ToString("o") }
            };
            File.WriteAllText(Path.Combine(targetDir, "config.json"), ser.Serialize(cfg));

            // Write clean uninstaller script
            log("Creating uninstaller script...", 68);
            string uninst = "@echo off\r\n" +
                            "echo Removing MeshPool...\r\n" +
                            "taskkill /F /IM MeshPool-Launcher.exe >nul 2>&1\r\n" +
                            "taskkill /F /IM mesh-agent.exe >nul 2>&1\r\n" +
                            "taskkill /F /IM mesh-coordinator.exe >nul 2>&1\r\n" +
                            "reg delete \"HKCU\\Software\\Microsoft\\Windows\\CurrentVersion\\Run\" /v MeshPool /f >nul 2>&1\r\n" +
                            "del \"%USERPROFILE%\\Desktop\\MeshPool.lnk\" >nul 2>&1\r\n" +
                            "del \"%APPDATA%\\Microsoft\\Windows\\Start Menu\\Programs\\MeshPool.lnk\" >nul 2>&1\r\n" +
                            "echo MeshPool uninstalled cleanly. Remove folder manually if in use:\r\n" +
                            "echo " + targetDir + "\r\n";
            File.WriteAllText(Path.Combine(targetDir, "Uninstall-MeshPool.cmd"), uninst);

            string launcher = Path.Combine(targetDir, "MeshPool-Launcher.exe");
            if (desktopShortcut)
            {
                log("Creating Desktop shortcut...", 75);
                CreateShortcut(Path.Combine(Environment.GetFolderPath(Environment.SpecialFolder.DesktopDirectory), "MeshPool.lnk"), launcher, "", targetDir, "MeshPool Distributed AI & Compute");
            }
            if (startMenuShortcut)
            {
                log("Creating Start Menu shortcut...", 82);
                string smDir = Path.Combine(Environment.GetFolderPath(Environment.SpecialFolder.StartMenu), "Programs");
                Directory.CreateDirectory(smDir);
                CreateShortcut(Path.Combine(smDir, "MeshPool.lnk"), launcher, "", targetDir, "MeshPool Distributed AI & Compute");
            }
            if (autoStart)
            {
                log("Enabling start on Windows sign-in...", 88);
                using (var key = Registry.CurrentUser.OpenSubKey(@"Software\Microsoft\Windows\CurrentVersion\Run", true))
                {
                    if (key != null) key.SetValue("MeshPool", "\"" + launcher + "\" --background");
                }
            }

            if (runProfile)
            {
                log("Running silent hardware profiler...", 92);
                string agent = Path.Combine(targetDir, "mesh-agent.exe");
                if (File.Exists(agent))
                {
                    var psi = new ProcessStartInfo
                    {
                        FileName = agent,
                        Arguments = "profile",
                        UseShellExecute = false,
                        RedirectStandardOutput = true,
                        CreateNoWindow = true
                    };
                    using (var p = Process.Start(psi))
                    {
                        string output = p.StandardOutput.ReadToEnd();
                        p.WaitForExit(15000);
                        try
                        {
                            var prof = ser.Deserialize<Dictionary<string, object>>(output);
                            if (prof != null && prof.ContainsKey("tier"))
                            {
                                string tier = prof["tier"].ToString();
                                string rec = prof.ContainsKey("single_node_recommendation") ? prof["single_node_recommendation"].ToString() : "";
                                profileSummary = "Detected: " + tier + "  |  Local Model: " + rec;
                                log(profileSummary, 98);
                            }
                        }
                        catch { log("Profile captured.", 98); }
                    }
                }
            }
            log("Installation completed successfully!", 100);
        }

        private static void ExtractZipOverwrite(string zipPath, string destDir)
        {
            string fullDest = Path.GetFullPath(destDir);
            using (var archive = ZipFile.OpenRead(zipPath))
            {
                foreach (var entry in archive.Entries)
                {
                    string outPath = Path.GetFullPath(Path.Combine(fullDest, entry.FullName));
                    if (!outPath.StartsWith(fullDest, StringComparison.OrdinalIgnoreCase)) continue;
                    if (string.IsNullOrEmpty(entry.Name))
                    {
                        Directory.CreateDirectory(outPath);
                        continue;
                    }
                    Directory.CreateDirectory(Path.GetDirectoryName(outPath));
                    entry.ExtractToFile(outPath, true);
                }
            }
        }

        private static void CreateShortcut(string lnkPath, string target, string args, string workDir, string desc)
        {
            try
            {
                Type shellType = Type.GetTypeFromProgID("WScript.Shell");
                object shell = Activator.CreateInstance(shellType);
                object shortcut = shellType.InvokeMember("CreateShortcut", BindingFlags.InvokeMethod, null, shell, new object[] { lnkPath });
                Type scType = shortcut.GetType();
                scType.InvokeMember("TargetPath", BindingFlags.SetProperty, null, shortcut, new object[] { target });
                scType.InvokeMember("Arguments", BindingFlags.SetProperty, null, shortcut, new object[] { args });
                scType.InvokeMember("WorkingDirectory", BindingFlags.SetProperty, null, shortcut, new object[] { workDir });
                scType.InvokeMember("Description", BindingFlags.SetProperty, null, shortcut, new object[] { desc });
                scType.InvokeMember("Save", BindingFlags.InvokeMethod, null, shortcut, null);
            }
            catch { }
        }
    }

    static class Program
    {
        [STAThread]
        static int Main(string[] args)
        {
            // Support silent install / uninstall for automated verification & lab admin scripts:
            //   MeshPool-Setup.exe /S /D=C:\Path /ROLE=owner|friend|lab
            //   MeshPool-Setup.exe /UNINSTALL /D=C:\Path
            bool silent = false;
            bool uninstall = false;
            string dir = Path.Combine(Environment.GetFolderPath(Environment.SpecialFolder.LocalApplicationData), "Programs", "MeshPool");
            string role = "owner";
            string coord = "http://127.0.0.1:9000";
            string pool = "local-pool";
            string zone = "home";

            foreach (var a in args)
            {
                if (string.Equals(a, "/S", StringComparison.OrdinalIgnoreCase)) silent = true;
                else if (string.Equals(a, "/UNINSTALL", StringComparison.OrdinalIgnoreCase)) uninstall = true;
                else if (a.StartsWith("/D=", StringComparison.OrdinalIgnoreCase)) dir = a.Substring(3).Trim('"');
                else if (a.StartsWith("/ROLE=", StringComparison.OrdinalIgnoreCase)) role = a.Substring(6).Trim('"').ToLowerInvariant();
                else if (a.StartsWith("/COORD=", StringComparison.OrdinalIgnoreCase)) coord = a.Substring(7).Trim('"');
                else if (a.StartsWith("/POOL=", StringComparison.OrdinalIgnoreCase)) pool = a.Substring(6).Trim('"');
                else if (a.StartsWith("/ZONE=", StringComparison.OrdinalIgnoreCase)) zone = a.Substring(6).Trim('"');
            }

            if (uninstall)
            {
                foreach (var procName in new[] { "MeshPool-Launcher", "mesh-agent", "mesh-coordinator" })
                {
                    foreach (var p in Process.GetProcessesByName(procName))
                    {
                        try { p.Kill(); p.WaitForExit(1500); } catch { }
                    }
                }
                if (Directory.Exists(dir)) Directory.Delete(dir, true);
                return 0;
            }

            if (silent)
            {
                string prof;
                InstallerCore.PerformInstall(dir, role, coord, pool, zone, false, false, true, false, (m, p) => Console.WriteLine("[" + p + "%] " + m), out prof);
                return 0;
            }

            Application.EnableVisualStyles();
            Application.SetCompatibleTextRenderingDefault(false);
            Application.Run(new SetupForm());
            return 0;
        }
    }
}
