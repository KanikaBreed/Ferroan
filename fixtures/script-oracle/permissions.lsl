default
{
    state_entry()
    {
        llSay(0, "mask " + (string)llGetPermissions());
        llTakeControls(CONTROL_LBUTTON, TRUE, FALSE);
        llRequestPermissions(llGetOwner(), PERMISSION_TAKE_CONTROLS);
    }
    run_time_permissions(integer mask)
    {
        llSay(0, "grant " + (string)mask);
        llTakeControls(CONTROL_LBUTTON, TRUE, FALSE);
    }
}
