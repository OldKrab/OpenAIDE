package io.openaide.android;

final class SetupPagePolicy {
    static final String ORIGIN = "https://app.openaide.invalid/";

    static String asset(String address) {
        if ((ORIGIN + "index.html").equals(address)) return "setup/index.html";
        if ((ORIGIN + "style.css").equals(address)) return "setup/style.css";
        if ((ORIGIN + "app.js").equals(address)) return "setup/app.js";
        return null;
    }

    /** What the page's install step stands for; each must hold once an install has finished. */
    private static final String[] INSTALL_CHECKS = {"node", "nodeVersion", "npm", "git", "agent", "agentVersion", "runtime"};

    /** The checks an install left unmet, as fixed names that are safe in diagnostics. */
    static java.util.List<String> unmetAfterInstall(org.json.JSONObject checks) {
        java.util.List<String> unmet = new java.util.ArrayList<>();
        for (String check : INSTALL_CHECKS) if (!checks.optBoolean(check)) unmet.add(check);
        return unmet;
    }

    static boolean opensSettings(ConnectionProfile profile, String source, String destination, boolean mainFrame, boolean gesture) {
        return mainFrame && gesture && profile.owns(source) && "openaide://connection-settings".equals(destination);
    }

    /** Settings sections that show phone controls: background work, paired computers, phone setup. */
    private static final java.util.Set<String> PHONE_SECTIONS = java.util.Set.of("general", "remote", "troubleshooting");

    /**
     * Switching the computer in use works from every page, so the switcher in the Task
     * navigation needs no Settings route (ADR-0070). Every other connection command
     * changes this phone's setup and stays limited to the Settings sections.
     */
    private static final java.util.Set<String> EVERY_PAGE_ACTIONS = java.util.Set.of("use_computer", "local", "cancel_switch");

    /**
     * Switch commands are answered when the switch ends, not when they are accepted.
     * Forgetting is one: forgetting the computer in use moves to this phone first.
     */
    private static final java.util.Set<String> SWITCH_ACTIONS = java.util.Set.of("use_computer", "use_ssh", "local", "cancel_switch", "forget_computer");

    // SSH replaces a remote App Server. Only these commands belong to the phone installer.
    private static final java.util.Set<String> APP_UPDATES = java.util.Set.of("update_check", "update_download",
        "update_cancel", "update_install", "update_notes", "update_beta_releases");

    static boolean updatesPhone(String action) { return APP_UPDATES.contains(action); }

    static boolean switchesComputer(String action) { return SWITCH_ACTIONS.contains(action); }

    static boolean allowedOnEveryPage(String action) { return EVERY_PAGE_ACTIONS.contains(action); }

    /**
     * What the workspace page may ask while this phone is not the computer in use; its
     * local tools wait for the phone to be in use. Setup stays allowed: it is how an
     * unready phone becomes usable (ADR-0070), and its own page runs those tools.
     * Battery access is the app's own: a paired computer's Task notifications need it too.
     */
    private static final java.util.Set<String> REMOTE_ACTIONS = java.util.Set.of("state", "close", "pair_setup", "phone_setup", "app_settings", "diagnostics",
        "ssh_add", "use_ssh", "forget_ssh", "stop_ssh", "update_ssh", "background", "battery", "remote_check");

    static boolean allowedWhileRemote(String action) { return REMOTE_ACTIONS.contains(action); }

    /** A command name as it may be logged: fixed command words pass, anything else is "other". */
    static String safeAction(String action) {
        return action != null && action.matches("[a-z_]{1,40}") ? action : "other";
    }

    static boolean isConnectionRoute(ConnectionProfile profile, String address) {
        if (!profile.owns(address)) return false;
        try {
            java.net.URI uri = java.net.URI.create(address);
            if (!"/settings".equals(uri.getPath()) && !"/settings/".equals(uri.getPath())) return false;
            if (uri.getRawQuery() == null) return false;
            int matches = 0;
            for (String parameter : uri.getRawQuery().split("&")) {
                String[] parts = parameter.split("=", 2);
                if (!"tab".equals(java.net.URLDecoder.decode(parts[0], "UTF-8"))) continue;
                if (parts.length != 2 || !PHONE_SECTIONS.contains(java.net.URLDecoder.decode(parts[1], "UTF-8"))) return false;
                matches++;
            }
            return matches == 1;
        } catch (Exception error) { return false; }
    }
}
