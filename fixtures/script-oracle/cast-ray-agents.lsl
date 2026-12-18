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

string Dump(list L)
{
    integer n = llGetListLength(L);
    string s = (string)n;
    integer i = 0;
    while (i < n)
    {
        integer t = llGetListEntryType(L, i);
        if (t == TYPE_KEY || t == TYPE_STRING) s = s + " " + (string)t + ":" + (string)llList2String(L, i);
        else if (t == TYPE_INTEGER) s = s + " i:" + (string)llList2Integer(L, i);
        else if (t == TYPE_FLOAT) s = s + " f:" + F(llList2Float(L, i));
        else if (t == TYPE_VECTOR) s = s + " v:" + V(llList2Vector(L, i));
        else s = s + " t:" + (string)t;
        i = i + 1;
    }
    return s;
}

default
{
    state_entry()
    {
        llSay(0, "all_types_count_eight " + Dump(llCastRay(<128,128,52>, <128,128,20>, [3, 8])));
        llSay(0, "reject_agents " + Dump(llCastRay(<128,128,52>, <128,128,20>, [0, 1, 3, 8])));
        llSay(0, "reject_nonphysical " + Dump(llCastRay(<128,128,52>, <128,128,20>, [0, 4, 3, 8])));
    }
}
