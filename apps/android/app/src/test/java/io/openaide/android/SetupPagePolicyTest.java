package io.openaide.android;

import org.junit.Test;
import static org.junit.Assert.*;

public class SetupPagePolicyTest {
    @Test public void anInstallNamesWhatItLeftUnmet() throws Exception {
        org.json.JSONObject checks = new org.json.JSONObject().put("node", true).put("nodeVersion", false).put("npm", true)
            .put("git", true).put("agent", true).put("agentVersion", true).put("runtime", true);
        assertEquals(java.util.List.of("nodeVersion"), SetupPagePolicy.unmetAfterInstall(checks));
        assertEquals(java.util.List.of(), SetupPagePolicy.unmetAfterInstall(checks.put("nodeVersion", true)));
    }

    @Test public void connectionCommandsRequireTheOwnedSettingsSubmenu() {
        ConnectionProfile profile = ConnectionProfile.local();
        assertTrue(SetupPagePolicy.isConnectionRoute(profile, profile.endpoint + "settings?tab=remote"));
        assertTrue(SetupPagePolicy.isConnectionRoute(profile, profile.endpoint + "settings?tab=general"));
        assertTrue(SetupPagePolicy.isConnectionRoute(profile, profile.endpoint + "settings/?tab=troubleshooting&source=menu"));
        for (String address : new String[]{"https://evil.example/settings?tab=remote", profile.endpoint + "settings",
            profile.endpoint + "tasks?tab=remote", profile.endpoint + "settings?tab=agents", profile.endpoint + "settings?tab=remote&tab=remote",
            profile.endpoint + "settings?tab=remote&tab=agents", profile.endpoint + "settings?tab=%", profile.endpoint + "settings?tab=remote-other"})
            assertFalse(SetupPagePolicy.isConnectionRoute(profile, address));
    }

    @Test public void onlyThePhoneInstallerGetsAppUpdates() {
        assertTrue(SetupPagePolicy.updatesPhone("update_install"));
        assertFalse(SetupPagePolicy.updatesPhone("update_ssh"));
        assertTrue(SetupPagePolicy.allowedWhileRemote("update_ssh"));
        for (String action : new String[]{"update_ssh", "rename_computer", "remember_version"})
            assertFalse(SetupPagePolicy.allowedOnEveryPage(action));
    }

    @Test public void onlySwitchingComputersWorksFromEveryPage() {
        assertTrue(SetupPagePolicy.allowedOnEveryPage("use_computer"));
        assertTrue(SetupPagePolicy.allowedOnEveryPage("local"));
        assertTrue(SetupPagePolicy.allowedOnEveryPage("cancel_switch"));
        for (String action : new String[]{"state", "forget_computer", "pair_setup", "install", "grant", "background", "diagnostics", ""})
            assertFalse(SetupPagePolicy.allowedOnEveryPage(action));
    }

    @Test public void phoneSetupStaysReachableWhileAnotherComputerIsInUse() {
        // Settings offers Set up only while another computer is in use, so refusing it there strands the phone.
        assertTrue(SetupPagePolicy.allowedWhileRemote("phone_setup"));
        for (String action : new String[]{"state", "close", "pair_setup", "app_settings", "diagnostics", "ssh_add", "use_ssh",
            "forget_ssh", "stop_ssh", "update_ssh", "background", "battery", "remote_check"})
            assertTrue(SetupPagePolicy.allowedWhileRemote(action));
    }

    @Test public void localToolsWaitForThePhoneToBeInUse() {
        for (String action : new String[]{"check", "install", "termux", "get_termux", "access", "grant", "signin", "termux_settings", ""})
            assertFalse(SetupPagePolicy.allowedWhileRemote(action));
    }

    @Test public void onlyFixedCommandWordsAreLogged() {
        assertEquals("use_computer", SetupPagePolicy.safeAction("use_computer"));
        for (String action : new String[]{null, "", "Use computer", "use-computer", "x".repeat(41), "id=secret"})
            assertEquals("other", SetupPagePolicy.safeAction(action));
    }

    @Test public void onlySwitchCommandsAreAnsweredWhenTheSwitchEnds() {
        for (String action : new String[]{"use_computer", "use_ssh", "local", "cancel_switch", "forget_computer"}) assertTrue(SetupPagePolicy.switchesComputer(action));
        for (String action : new String[]{"state", "pair_setup", "update_check", ""}) assertFalse(SetupPagePolicy.switchesComputer(action));
    }

    @Test public void servesOnlyBundledSetupAssets() {
        assertEquals("setup/index.html", SetupPagePolicy.asset("https://app.openaide.invalid/index.html"));
        assertEquals("setup/app.js", SetupPagePolicy.asset("https://app.openaide.invalid/app.js"));
        for (String address : new String[]{"https://evil.example/index.html", "file:///etc/passwd", "content://provider/file",
            "https://app.openaide.invalid/../start-termux.sh", "https://app.openaide.invalid/app.js?injected=1", "https://app.openaide.invalid:443/index.html"})
            assertNull(SetupPagePolicy.asset(address));
    }

    @Test public void onlyUserActivatedOwnedMainFrameCanOpenSettings() {
        ConnectionProfile profile = ConnectionProfile.local();
        String source = profile.endpoint + "settings";
        String destination = "openaide://connection-settings";
        assertTrue(SetupPagePolicy.opensSettings(profile, source, destination, true, true));
        assertFalse(SetupPagePolicy.opensSettings(profile, source, destination, false, true));
        assertFalse(SetupPagePolicy.opensSettings(profile, source, destination, true, false));
        assertFalse(SetupPagePolicy.opensSettings(profile, "https://evil.example", destination, true, true));
        assertFalse(SetupPagePolicy.opensSettings(profile, source, destination + "?action=install", true, true));
    }
}
