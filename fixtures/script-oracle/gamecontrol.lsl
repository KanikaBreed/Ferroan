default
{
    state_entry()
    {
        llSay(0, "mode str " + (string)llGetGameControlMode("not a key"));
        llSay(0, "mode key " + (string)llGetGameControlMode((key)"00000000-0000-0000-0000-000000000000"));
        llSay(0, "axes str " + (string)llGetListLength(llGetGameControlModeAxes("not a key")));
        llSay(0, "axes key " + (string)llGetListLength(llGetGameControlModeAxes((key)"00000000-0000-0000-0000-000000000000")));
        llSay(0, "buttons str " + (string)llGetGameControlModeButtons("not a key"));
        llSay(0, "buttons key " + (string)llGetGameControlModeButtons((key)"00000000-0000-0000-0000-000000000000"));
        llPointAt(<1.0, 2.0, 3.0>);
        llSay(0, "after pointat");
        llStopPointAt();
        llSay(0, "after stoppointat");
        llOpenFloater("floater", "http://example.invalid/", []);
        llSay(0, "after openfloater");
        llCloseFloater("floater");
        llSay(0, "after closefloater");
    }
}
