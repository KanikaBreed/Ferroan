default
{
    state_entry()
    {
        llSay(0, "entry mask " + (string)llGetPermissions());
        llTakeControls(CONTROL_LBUTTON, TRUE, FALSE);
    }
    changed(integer n)
    {
        llSay(0, "changed mask " + (string)llGetPermissions());
        llSay(0, "changed key " + (string)llGetPermissionsKey());
    }
}
