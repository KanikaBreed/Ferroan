string F(float f)
{
    if (f != f) return "nan";
    string s = "+";
    if (f < 0.0)
    {
        s = "-";
        f = -f;
    }
    else if (f == 0.0)
    {
        if (llAtan2(0.0, f) > 1.0) s = "-";
        return s + "0";
    }
    if (f - f != 0.0) return s + "inf";
    integer e = 0;
    while (f >= 2.0)
    {
        f = f / 2.0;
        e = e + 1;
    }
    while (f < 1.0)
    {
        f = f * 2.0;
        e = e - 1;
    }
    return s + (string)((integer)(f * 8388608.0)) + "p" + (string)(e - 23);
}

string V(vector v)
{
    return "<" + F(v.x) + "," + F(v.y) + "," + F(v.z) + ">";
}

string G(integer face)
{
    return V(llGetColor(face));
}

string A(integer face)
{
    return F(llGetAlpha(face));
}

string S()
{
    return (string)llGetNumberOfSides();
}

string LS(integer link)
{
    return (string)llGetLinkNumberOfSides(link);
}

string SC(vector c, integer face)
{
    llSetColor(c, face);
    return V(llGetColor(face));
}

string SA(float a, integer face)
{
    llSetAlpha(a, face);
    return F(llGetAlpha(face));
}

string LC(integer link, vector c, integer face)
{
    llSetLinkColor(link, c, face);
    return V(llGetColor(face));
}

string LA(integer link, float a, integer face)
{
    llSetLinkAlpha(link, a, face);
    return F(llGetAlpha(face));
}

default
{
    state_entry()
    {
        llSay(0, "sides_initial " + S());
        llSay(0, "colour_f0_initial " + G(0));
        llSay(0, "colour_all_initial " + G(-1));
        llSay(0, "alpha_f0_initial " + A(0));
        llSay(0, "alpha_all_initial " + A(-1));
        llSay(0, "set_f0_red " + SC(<1.0,0.0,0.0>, 0));
        llSay(0, "get_f1_untouched " + G(1));
        llSay(0, "alpha_f0_kept " + A(0));
        llSay(0, "set_f1_green " + SC(<0.0,1.0,0.0>, 1));
        llSay(0, "set_f2_blue " + SC(<0.0,0.0,1.0>, 2));
        llSay(0, "get_all_mixed " + G(-1));
        llSay(0, "get_f0_mixed " + G(0));
        llSay(0, "get_f3_default " + G(3));
        llSay(0, "get_f6_past " + G(6));
        llSay(0, "get_f45_past " + G(45));
        llSay(0, "get_f_neg2 " + G(-2));
        llSay(0, "set_f6_past " + SC(<0.5,0.5,0.5>, 6));
        llSay(0, "get_f0_after_past " + G(0));
        llSay(0, "set_neg2 " + SC(<0.5,0.5,0.5>, -2));
        llSay(0, "get_f0_after_neg2 " + G(0));
        llSay(0, "set_all_white " + SC(<1.0,1.0,1.0>, -1));
        llSay(0, "get_f0_after_all " + G(0));
        llSay(0, "get_f5_after_all " + G(5));
        llSay(0, "get_all_after_all " + G(-1));
        llSay(0, "clamp_high " + SC(<2.0,-1.0,0.5>, 0));
        llSay(0, "get_f0_clamped " + G(0));
        llSay(0, "set_alpha_f0 " + SA(0.5, 0));
        llSay(0, "get_colour_f0_kept " + G(0));
        llSay(0, "set_alpha_past " + SA(0.25, 6));
        llSay(0, "get_alpha_f0_kept " + A(0));
        llSay(0, "set_alpha_all " + SA(0.75, -1));
        llSay(0, "get_alpha_f0 " + A(0));
        llSay(0, "get_alpha_f5 " + A(5));
        llSay(0, "get_alpha_all " + A(-1));
        llSay(0, "sides_after " + S());
        llSay(0, "link_sides_this " + LS(-4));
        llSay(0, "link_sides_root " + LS(1));
        llSay(0, "link_sides_zero " + LS(0));
        llSay(0, "link_sides_set " + LS(-1));
        llSay(0, "link_sides_children " + LS(-3));
        llSay(0, "link_sides_others " + LS(-2));
        llSay(0, "link_sides_two " + LS(2));
        llSay(0, "link_sides_past " + LS(99));
        llSay(0, "link_sides_neg5 " + LS(-5));
        llSay(0, "link_root_colour " + LC(1, <0.0625,0.125,0.25>, 0));
        llSay(0, "link_root_alpha " + LA(1, 0.0625, 0));
        llSay(0, "link_root_host " + G(0));
        llSay(0, "link_children_colour " + LC(-3, <0.25,0.5,0.75>, 1));
        llSay(0, "link_children_host " + G(1));
        llSay(0, "link_this_colour " + LC(-4, <0.125,0.5,0.25>, 2));
        llSay(0, "link_this_alpha " + LA(-4, 0.375, 2));
        llSay(0, "link_this_host " + G(2));
        llSay(0, "link_others_colour " + LC(-2, <0.5,0.25,0.125>, 1));
        llSay(0, "link_others_alpha " + LA(-2, 0.1875, 1));
        llSay(0, "link_others_host " + G(1));
        llSay(0, "link_set_colour " + LC(-1, <0.75,0.75,0.75>, 0));
        llSay(0, "link_set_alpha " + LA(-1, 0.5625, 0));
        llSay(0, "link_set_host " + G(0));
        llSay(0, "link_past_colour " + LC(99, <0.25,0.25,0.25>, 3));
        llSay(0, "link_past_host " + G(3));
        llSay(0, "link_past_sides " + LS(99));
        llSay(0, "sides_final " + S());
    }
}
