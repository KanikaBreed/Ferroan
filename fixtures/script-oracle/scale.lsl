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

string SC(vector v)
{
    llSetScale(v);
    return V(llGetScale());
}

default
{
    state_entry()
    {
        llSay(0, "get_initial " + V(llGetScale()));
        llSay(0, "set_roundtrip " + SC(<2.5,-3.25,0.75>));
        llSay(0, "set_identity " + SC(<1.0,1.0,1.0>));
        llSay(0, "set_below_floor " + SC(<0.001,0.0,-1.0>));
        llSay(0, "set_above_ceiling " + SC(<100.0,64.0,255.9>));
        llSay(0, "set_at_bounds " + SC(<0.01,64.0,1.0>));
        llSay(0, "set_nan " + SC(<llSqrt(-1.0),1.0,2.0>));
        llSay(0, "set_inf " + SC(<llPow(0.0,-1.0),1.0,2.0>));
    }
}
