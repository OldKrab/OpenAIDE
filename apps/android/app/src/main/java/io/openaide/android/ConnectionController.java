package io.openaide.android;

import android.app.Activity;
import android.content.ClipData;
import android.content.ClipboardManager;
import android.content.Context;
import android.content.ContextWrapper;
import android.content.Intent;
import android.content.pm.PackageManager;
import android.net.Uri;
import android.os.PowerManager;
import android.os.SystemClock;
import android.provider.Settings;
import java.util.concurrent.ExecutorService;
import java.util.concurrent.Executors;
import org.json.JSONObject;

final class ConnectionController extends ContextWrapper {
    interface View {
        void render(JSONObject state);
        void changed();
        void close();
        /** Opens the full-screen setup, which owns pairing because it must work with no workspace. */
        void setup(String screen);
    }
    private static final String PERMISSION = "com.termux.permission.RUN_COMMAND";
    static final int SCAN_REQUEST = 4;
    private final Activity activity;
    private final View view;
    private final boolean localTools;
    private final ExecutorService worker = Executors.newSingleThreadExecutor();
    private final AndroidDiagnostics diagnostics = new AndroidDiagnostics();
    private JSONObject checks;
    private boolean busy;
    private boolean disposed;
    private boolean recheckOnReturn;
    private boolean verifyingInstall;
    private String notice = "";
    /** The outcome of the last Stop of an SSH Computer; the Remote section shows it. */
    private String sshNotice = "";
    private long operationStarted;
    private int operationSequence;
    private String operationName;
    private final ComputerSwitch<?> switcher;
    /** A switch this page started is connecting; the page offers Cancel while every other control waits. */
    private boolean switching;

    ConnectionController(Activity activity, View view, boolean localTools) {
        super(activity);
        this.activity = activity;
        this.view = view;
        this.localTools = localTools;
        switcher = RemotePairing.computerSwitch(activity, () -> { if (!isDestroyed()) changed(); });
    }

    void receive(JSONObject message) {
        if (disposed) return;
        String command = message.optString("action");
        if (!localTools && !SetupPagePolicy.allowedWhileRemote(command)) {
            diagnostics.record("setup_command_refused", SetupPagePolicy.safeAction(command), 0, 0);
            notice = "Switch to this phone before managing local tools.";
            emit();
            return;
        }
        try { action(message); }
        catch (Exception error) { notice = "That action could not finish. Please try again."; emit(); }
    }

    /**
     * Switches the computer in use, connecting first (ADR-0070); [reply] answers
     * the page once, before a switch that took effect replaces it.
     */
    void switchComputer(JSONObject message, ComputerSwitch.Reply reply) {
        if (disposed) { reply.done(null, "Phone settings are unavailable. Reopen Settings and try again."); return; }
        String action = message.optString("action");
        if (action.equals("cancel_switch")) { reply.done(switcher.cancel() ? "cancelled" : "unchanged", null); return; }
        ConnectionStore store = new ConnectionStore(this);
        // The switcher names an SSH Computer by its prefixed id; Settings' own row sends "use_ssh".
        String target = action.equals("use_computer") ? message.optString("id")
            : action.equals("use_ssh") ? ComputerSwitch.SSH_PREFIX + message.optString("id") : null;
        String operationId = message.has("operationId") ? message.optString("operationId") : null;
        if (action.equals("forget_computer")) { forget(message.optString("id"), operationId, reply); return; }
        // An SSH Computer in use is a source of its own, so returning to this phone is a switch.
        switcher.request(store.inUseTarget(), target, operationId, reply);
    }

    /** The workspace and setup page share the same choice of where Forget leads. */
    private void forget(String id, String operationId, ComputerSwitch.Reply reply) {
        ConnectionStore store = new ConnectionStore(this);
        ComputerForget.Pairings pairings = new ComputerForget.Pairings() {
            @Override public String inUse() {
                ConnectionStore.PairedServer selected = store.usesPaired() ? store.pairedServer() : null;
                return selected == null ? null : selected.id;
            }
            @Override public boolean phoneReady() { return thisDeviceReady(ConnectionController.this, store); }
            @Override public void forget(String forgotten) { store.forgetPaired(forgotten); }
            @Override public void showConnection() {
                RemoteNode.INSTANCE.disconnect();
                // Let the WebView receive the reply before replacing it.
                activity.getWindow().getDecorView().post(() -> { if (!isDestroyed()) changed(); });
            }
        };
        String operation = ComputerSwitch.Companion.operationId(operationId);
        long started = SystemClock.elapsedRealtime();
        diagnostics.record("connection_computer_forgotten", "started", 1, 0, java.util.Map.of("operation_id", operation));
        ComputerForget.INSTANCE.forget(id, operation, pairings, switcher,
            (outcome, fields) -> diagnostics.record("connection_computer_forgotten", outcome, 1,
                SystemClock.elapsedRealtime() - started, fields), this::emit, reply);
    }

    private void action(JSONObject message) throws Exception {
        String action = message.optString("action");
        if (action.equals("state")) { emit(); return; }
        if (action.equals("cancel_switch")) { switcher.cancel(); return; }
        if (busy && !action.equals("close")) return;
        notice = "";
        sshNotice = "";
        // With no workspace selected, null already names this phone. A normal
        // switch to null would answer "unchanged" and strand setup on its last step.
        if (action.equals("local") && !getSharedPreferences("connection", MODE_PRIVATE).getBoolean("configured", false)) {
            new ConnectionStore(this).selectLocal();
            changed();
            return;
        }
        // The setup page is where the phone lands when the computer in use cannot be reached,
        // so it switches through the same connect-first switch as the workspace (ADR-0070).
        if (SetupPagePolicy.switchesComputer(action)) { switchFromPage(message); return; }
        switch (action) {
            case "close": view.close(); break;
            case "state": emit(); break;
            case "check": check(); break;
            case "remote_check": remoteCheck(); break;
            case "pair_setup": view.setup("remote"); break;
            case "phone_setup": view.setup("local"); break;
            case "scan": scan(); break;
            case "pair": pair(message.optString("code")); break;
            case "ssh_add":
                if (BuildConfig.SSH_APP_SERVER_SHA256.isEmpty()) { unavailableInBuild("ssh"); break; }
                SshSetup.start(activity, this::changed);
                break;
            case "forget_ssh": {
                ConnectionStore store = new ConnectionStore(this);
                SshComputers.Computer selected = store.sshComputer();
                boolean current = selected != null && selected.id.equals(message.optString("id"));
                store.forgetSsh(message.optString("id"));
                diagnostics.record("connection_ssh_forgotten", current ? "current" : "other", 0, 0);
                if (current) { SshServer.reset(); changed(); } else emit();
                break;
            }
            case "stop_ssh": stopSsh(message.optString("id")); break;
            case "update_ssh":
                // The Frontend showed what the replacement interrupts; reconnecting replaces it.
                if (!new ConnectionStore(this).usesSsh()) { emit(); break; }
                diagnostics.record("connection_ssh_update", "confirmed", 0, 0);
                SshServer.update();
                changed();
                break;
            case "install": install(); break;
            case "termux": launchTermux(); break;
            case "get_termux": open(new Intent(Intent.ACTION_VIEW, Uri.parse("https://github.com/termux/termux-app/releases"))); break;
            case "access":
                copy("mkdir -p ~/.termux; printf '\\nallow-external-apps=true\\n' >> ~/.termux/termux.properties; termux-reload-settings");
                recheckOnReturn = true;
                launchTermux();
                break;
            case "grant": requestPermissions(new String[]{PERMISSION}, 1); break;
            case "signin":
                // The check names the command of the agent that is installed: Codex or Claude.
                String signin = checks == null ? "" : checks.optString("signin");
                copy("claude".equals(signin) ? "claude" : "codex login");
                recheckOnReturn = true;
                launchTermux();
                break;
            case "battery": open(new Intent(Settings.ACTION_IGNORE_BATTERY_OPTIMIZATION_SETTINGS)); break;
            case "termux_settings": open(new Intent(Settings.ACTION_APPLICATION_DETAILS_SETTINGS, Uri.parse("package:com.termux"))); break;
            case "app_settings": open(new Intent(Settings.ACTION_APPLICATION_DETAILS_SETTINGS, Uri.parse("package:" + getPackageName()))); break;
            case "background":
                boolean enabled = message.optBoolean("enabled", true);
                getSharedPreferences("connection", MODE_PRIVATE).edit().putBoolean("background", enabled).apply();
                diagnostics.record("background_work", enabled ? "turned_on" : "turned_off", 0, 0);
                if (!enabled) stopService(new Intent(this, BackgroundService.class));
                else startForegroundService(new Intent(this, BackgroundService.class).putExtra("visible", true));
                emit();
                break;
            case "diagnostics": shareDiagnostics(); break;
            default:
                // A command this page cannot run is a bug between the page and this controller; say so.
                diagnostics.record("setup_command_unknown", SetupPagePolicy.safeAction(action), 0, 0);
                notice = "That action is not available here. Share diagnostics if this keeps happening.";
                emit();
                break;
        }
    }

    private void check() {
        if (!installed("com.termux") || checkSelfPermission(PERMISSION) != PackageManager.PERMISSION_GRANTED) { emit(); return; }
        begin("setup_preflight", "Checking your phone…");
        TermuxCommand.run(this, "check-termux.sh", checkEnvironment(), (success, output) -> {
            if (isDestroyed()) return;
            checks = null;
            if (success) try { checks = new JSONObject(output.trim()); } catch (Exception ignored) { success = false; }
            boolean afterInstall = verifyingInstall;
            verifyingInstall = false;
            end(success, success ? "" : "Termux needs permission to connect. Complete the one-time connection step below.");
            if (afterInstall && success) reportUnmetInstall();
        });
    }

    /** An install can finish while a tool still cannot run; the page alone would just return to its step. */
    private void reportUnmetInstall() {
        var unmet = SetupPagePolicy.unmetAfterInstall(checks);
        if (unmet.isEmpty()) return;
        diagnostics.record("setup_install", "unmet", operationSequence, 0, java.util.Map.of("checks", String.join(",", unmet)));
        notice = "The install finished, but some tools still can’t run in Termux. Run pkg upgrade in Termux, then try again.";
        emit();
    }

    /** The runtime in Termux must be the app's own version; the check compares against it. */
    static String checkEnvironment() { return TermuxCommand.variable("OPENAIDE_VERSION", BundledRuntime.expectedVersion()); }

    private void install() {
        if (checks == null) { check(); return; }
        boolean needsRuntime = !checks.optBoolean("runtime");
        if (needsRuntime && !BundledRuntime.installable()) { unavailableInBuild("phone"); return; }
        begin("setup_install", "Preparing your workspace download…");
        worker.execute(() -> {
            String environment;
            try {
                environment = (needsRuntime ? (BundledRuntime.available() ? BundledRuntime.installEnvironment(this) : RuntimeRelease.installEnvironment()) : "")
                    + TermuxCommand.variable("OPENAIDE_CLAUDE_SDK_VERSION", BuildConfig.CLAUDE_SDK_VERSION);
            }
            catch (Exception error) {
                runOnUiThread(() -> end(false, "The Android workspace download is unavailable. Check your internet connection and try again later."));
                return;
            }
            runOnUiThread(() -> {
                if (isDestroyed()) return;
                notice = "Installing your workspace. This can take a few minutes…";
                emit();
                TermuxCommand.run(this, "install-termux.sh", environment, (success, output) -> {
                    if (isDestroyed()) return;
                    end(success, success ? "" : "Installation could not finish. Check your internet connection and available storage, then retry.");
                    if (success) { verifyingInstall = true; check(); }
                });
            });
        });
    }

    /**
     * A test build may leave out an App Server (see build.gradle). The page already marks it;
     * an action that needs it explains the missing part instead of failing later.
     */
    private void unavailableInBuild(String server) {
        diagnostics.record("setup_unavailable_in_build", server, 0, 0);
        notice = server.equals("ssh")
            ? "This build of OpenAIDE does not include the App Server for SSH computers. Install a release build to add one."
            : "This build of OpenAIDE does not include the App Server for this phone. Install a release build, or connect to a computer instead.";
        emit();
    }

    private void remoteCheck() {
        begin("setup_remote_check", "Checking the connection…");
        RemotePairing.check(this, (ok, message) -> end(ok, message));
    }

    private void scan() {
        // The scanner asks for the camera itself and returns here with the code's text.
        com.google.zxing.integration.android.IntentIntegrator scanner = new com.google.zxing.integration.android.IntentIntegrator(activity);
        scanner.setDesiredBarcodeFormats(com.google.zxing.integration.android.IntentIntegrator.QR_CODE);
        scanner.setPrompt("Scan the code shown on your computer");
        scanner.setBeepEnabled(false);
        scanner.setOrientationLocked(false);
        scanner.setRequestCode(SCAN_REQUEST);
        scanner.initiateScan();
    }

    private void pair(String code) {
        begin("setup_pairing_invite", "Pairing with your computer…");
        RemotePairing.redeem(this, code, (server, problem) -> {
            if (isDestroyed()) return;
            end(server != null, server != null ? "" : problem);
            if (server != null) changed();
        });
    }

    private void stopSsh(String id) {
        ConnectionStore store = new ConnectionStore(this);
        SshComputers.Computer computer = SshComputers.find(store.sshComputers(), id);
        if (computer == null) { emit(); return; }
        begin("ssh_stop", "Stopping OpenAIDE on " + computer.name + "…");
        SshServer.stop(this, computer, store, outcome -> {
            switch (outcome) {
                case "stopped": sshNotice = "OpenAIDE on " + computer.name + " stops once no app is connected to it."; break;
                case "notRunning": sshNotice = "OpenAIDE was not kept running on " + computer.name + "."; break;
                case "stillRunning": sshNotice = "OpenAIDE on " + computer.name + " did not stop yet. Try again in a moment."; break;
                default: sshNotice = SshServer.message(outcome);
            }
            end(java.util.Arrays.asList("stopped", "notRunning", "stillRunning").contains(outcome), "");
            return kotlin.Unit.INSTANCE;
        });
    }

    /**
     * Runs a switch the setup page asked for: the page shows what is connecting and offers
     * Cancel, a failure shows why, and a switch that took effect replaces the page.
     */
    private void switchFromPage(JSONObject message) {
        String action = message.optString("action");
        begin("setup_computer_switch", switchNotice(action, message.optString("id")));
        switching = true;
        emit();
        switchComputer(message, (outcome, problem) -> {
            switching = false;
            end(problem == null, problem == null ? "" : problem);
        });
    }

    private String switchNotice(String action, String id) {
        if (action.equals("local")) return "Switching to this phone…";
        String name = "";
        ConnectionStore store = new ConnectionStore(this);
        for (ConnectionStore.PairedServer server : store.pairedServers()) {
            if (server.id.equals(id)) name = server.name;
        }
        String sshId = action.equals("use_ssh") ? id : ComputerSwitch.Companion.sshId(id);
        SshComputers.Computer ssh = sshId == null ? null : SshComputers.find(store.sshComputers(), sshId);
        if (ssh != null) name = ssh.name;
        if (action.equals("forget_computer")) return "Forgetting " + (name.isEmpty() ? "that computer" : name) + "…";
        return "Connecting to " + (name.isEmpty() ? "that computer" : name) + "…";
    }

    private void begin(String operation, String text) {
        busy = true;
        notice = text;
        operationName = operation;
        operationSequence++;
        operationStarted = SystemClock.elapsedRealtime();
        diagnostics.record(operationName, "started", operationSequence, 0);
        emit();
    }

    private void end(boolean success, String text) {
        if (isDestroyed()) return;
        busy = false;
        notice = text;
        diagnostics.record(operationName, success ? "ready" : "failed", operationSequence, SystemClock.elapsedRealtime() - operationStarted);
        emit();
    }

    private void emit() {
        if (isDestroyed()) return;
        try {
            var preferences = getSharedPreferences("connection", MODE_PRIVATE);
            ConnectionStore store = new ConnectionStore(this);
            ConnectionStore.PairedServer computer = store.pairedServer();
            SshComputers.Computer ssh = store.sshComputer();
            PowerManager power = getSystemService(PowerManager.class);
            JSONObject state = new JSONObject().put("initial", activity.getIntent().getStringExtra("screen"))
                .put("configured", preferences.getBoolean("configured", false))
                .put("connected", activity.getIntent().getBooleanExtra("connected", false))
                .put("remote", store.usesPaired() || ssh != null).put("paired", !store.pairedServers().isEmpty())
                .put("computer", ssh != null ? ssh.name : computer == null ? "" : computer.name)
                .put("computers", computers(store))
                .put("thisDeviceReady", thisDeviceReady(this, store))
                .put("sshComputers", sshComputers(store))
                .put("ssh", sshStatus(ssh))
                .put("sshAvailable", !BuildConfig.SSH_APP_SERVER_SHA256.isEmpty()).put("phoneAvailable", BundledRuntime.installable()).put("sshNotice", sshNotice)
                .put("busy", busy).put("switching", switching).put("notice", notice)
                .put("termux", installed("com.termux")).put("permission", checkSelfPermission(PERMISSION) == PackageManager.PERMISSION_GRANTED)
                .put("checks", checks == null ? JSONObject.NULL : checks)
                .put("background", preferences.getBoolean("background", true))
                .put("appBattery", power.isIgnoringBatteryOptimizations(getPackageName()))
                .put("termuxBattery", power.isIgnoringBatteryOptimizations("com.termux"))
                .put("batterySaver", power.isPowerSaveMode())
                .put("notifications", getSystemService(android.app.NotificationManager.class).areNotificationsEnabled());
            view.render(state);
        } catch (Exception ignored) { }
    }

    /**
     * Whether the switcher may offer this phone: its workspace started here before, and
     * Termux and the permission to run commands in it are still in place.
     */
    static boolean thisDeviceReady(Context context, ConnectionStore store) {
        return store.localWorkspaceStarted() && installed(context, "com.termux")
            && context.checkSelfPermission(PERMISSION) == PackageManager.PERMISSION_GRANTED;
    }

    boolean setComputerPreference(JSONObject command) {
        if (disposed || !command.has("value")) return false;
        boolean saved = new ConnectionStore(this).setComputerPreference(command.optString("id"),
            "rename_computer".equals(command.optString("action")), command.optString("value").trim());
        if (saved) emit();
        return saved;
    }

    /** Every paired computer, with the one remote work goes to marked. */
    private static org.json.JSONArray computers(ConnectionStore store) throws org.json.JSONException {
        ConnectionStore.PairedServer selected = store.usesPaired() ? store.pairedServer() : null;
        org.json.JSONArray computers = new org.json.JSONArray();
        for (ConnectionStore.PairedServer server : store.pairedServers()) {
            computers.put(new JSONObject().put("id", server.id).put("name", server.name)
                .put("alias", store.alias(server.id)).put("lastVersion", store.lastVersion(server.id))
                .put("current", selected != null && selected.id.equals(server.id)));
        }
        // SSH Computers follow, switched to by their prefixed id (ADR-0070).
        SshComputers.Computer ssh = store.sshComputer();
        for (SshComputers.Computer computer : store.sshComputers()) {
            computers.put(new JSONObject().put("id", ComputerSwitch.SSH_PREFIX + computer.id).put("name", computer.name)
                .put("alias", store.alias(ComputerSwitch.SSH_PREFIX + computer.id)).put("lastVersion", store.lastVersion(ComputerSwitch.SSH_PREFIX + computer.id))
                .put("ssh", computer.destination()).put("current", ssh != null && ssh.id.equals(computer.id)));
        }
        return computers;
    }

    /** Every SSH Computer, with the one in use marked. */
    private static org.json.JSONArray sshComputers(ConnectionStore store) throws org.json.JSONException {
        SshComputers.Computer selected = store.sshComputer();
        org.json.JSONArray computers = new org.json.JSONArray();
        for (SshComputers.Computer computer : store.sshComputers()) {
            computers.put(new JSONObject().put("id", computer.id).put("name", computer.name)
                .put("destination", computer.destination()).put("current", selected != null && selected.id.equals(computer.id)));
        }
        return computers;
    }

    /** What the last launch learned about the App Server on the SSH Computer in use, or null. */
    private static Object sshStatus(SshComputers.Computer selected) throws org.json.JSONException {
        SshServer.Status status = SshServer.status();
        if (selected == null || status == null) return JSONObject.NULL;
        return new JSONObject().put("runningVersion", status.runningVersion)
            .put("targetVersion", BuildConfig.SSH_APP_SERVER_VERSION)
            .put("updateAvailable", status.updateAvailable).put("suggestLinger", status.suggestLinger);
    }

    private boolean installed(String name) { return installed(this, name); }

    private static boolean installed(Context context, String name) {
        try { context.getPackageManager().getPackageInfo(name, 0); return true; }
        catch (PackageManager.NameNotFoundException error) { return false; }
    }

    private void copy(String command) { getSystemService(ClipboardManager.class).setPrimaryClip(ClipData.newPlainText("OpenAIDE setup", command)); }
    private void launchTermux() {
        Intent launch = getPackageManager().getLaunchIntentForPackage("com.termux");
        if (launch != null) open(launch);
    }
    private void shareDiagnostics() {
        String snapshot = diagnostics.snapshot();
        int entries = snapshot.isEmpty() ? 0 : snapshot.split("\n", -1).length;
        try {
            Intent chooser = DiagnosticsShare.chooser(this, snapshot);
            diagnostics.record("diagnostics_share", "opened", entries, 0);
            open(chooser);
        } catch (java.io.IOException | IllegalArgumentException error) {
            diagnostics.record("diagnostics_share", "file_failed", entries, 0,
                java.util.Collections.singletonMap("class", error.getClass().getSimpleName()));
            notice = "Diagnostics could not be saved for sharing. Try again.";
            emit();
        }
    }

    private void open(Intent intent) {
        try { startActivity(intent); }
        catch (RuntimeException error) { notice = "This option is unavailable on your phone. Open Android Settings to continue."; emit(); }
    }
    private void changed() { view.changed(); }

    void onRequestPermissionsResult(int request, String[] permissions, int[] results) {
        if (request == 1) {
            if (results.length > 0 && results[0] == PackageManager.PERMISSION_GRANTED) check();
            else { notice = "Allow Termux command access in OpenAIDE’s Android app permissions to use this phone."; emit(); }
        }
    }

    void onActivityResult(int request, int result, Intent data) {
        if (request != SCAN_REQUEST) return;
        String code = com.google.zxing.integration.android.IntentIntegrator.parseActivityResult(result, data).getContents();
        if (code != null) pair(code);
    }

    /** Sends the current state without rechecking this phone's setup. */
    void refresh() { emit(); }

    void resume() {
        if (recheckOnReturn && !busy) { recheckOnReturn = false; check(); }
        else emit();
    }
    void dispose() {
        if (busy) diagnostics.record(operationName, "view_closed", operationSequence, SystemClock.elapsedRealtime() - operationStarted);
        disposed = true;
        // A page that goes away mid-switch cannot be answered; the switch ends with it.
        switcher.cancel();
        worker.shutdownNow();
    }
    private boolean isDestroyed() { return disposed || activity.isDestroyed(); }
    private void runOnUiThread(Runnable action) { activity.runOnUiThread(action); }
    private void requestPermissions(String[] permissions, int request) { activity.requestPermissions(permissions, request); }
    private void startActivityForResult(Intent intent, int request) { activity.startActivityForResult(intent, request); }
}
