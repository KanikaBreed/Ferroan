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
        llSay(0, "default_nearest_other " + Dump(llCastRay(<128,128,52>, <128,128,20>, [])));
        llSay(0, "data_flags_seven " + Dump(llCastRay(<128,128,52>, <128,128,20>, [2, 7])));
        llSay(0, "data_flags_normal " + Dump(llCastRay(<128,128,52>, <128,128,20>, [2, 1])));
        llSay(0, "data_flags_linknum " + Dump(llCastRay(<128,128,52>, <128,128,20>, [2, 4])));
        llSay(0, "data_flags_unknown_bit " + Dump(llCastRay(<128,128,52>, <128,128,20>, [2, 8])));
        llSay(0, "max_hits_two " + Dump(llCastRay(<128,128,52>, <128,128,20>, [3, 2])));
        llSay(0, "max_hits_four " + Dump(llCastRay(<128,128,52>, <128,128,20>, [3, 4])));
        llSay(0, "max_hits_three_hundred " + Dump(llCastRay(<128,128,52>, <128,128,20>, [3, 300])));
        llSay(0, "reject_land " + Dump(llCastRay(<128,128,52>, <128,128,20>, [0, 8, 3, 4])));
        llSay(0, "reject_nonphysical " + Dump(llCastRay(<128,128,52>, <128,128,20>, [0, 4, 3, 4])));
        llSay(0, "reject_physical " + Dump(llCastRay(<128,128,52>, <128,128,20>, [0, 2, 3, 4])));
        llSay(0, "detect_phantom_all " + Dump(llCastRay(<128,128,52>, <128,128,20>, [1, 1, 3, 8])));
        llSay(0, "detect_phantom_nearest " + Dump(llCastRay(<128,128,52>, <128,128,20>, [1, 7, 3, 1])));
        llSay(0, "self_only_ray " + Dump(llCastRay(<128,128,47>, <128,128,44.5>, [])));
        llSay(0, "miss_ray " + Dump(llCastRay(<128,128,52>, <128,128,47>, [])));
        llSay(0, "short_ray " + Dump(llCastRay(<128,128,52>, <128,128,52.0005>, [])));
        llSay(0, "zero_count " + Dump(llCastRay(<128,128,52>, <128,128,20>, [3, 0])));
        llSay(0, "odd_options " + Dump(llCastRay(<128,128,52>, <128,128,20>, [3, 2, 1])));
        llSay(0, "float_count " + Dump(llCastRay(<128,128,52>, <128,128,20>, [3, 1.9])));
        llSay(0, "text_count " + Dump(llCastRay(<128,128,52>, <128,128,20>, [3, "3"])));
        llSay(0, "last_count_wins " + Dump(llCastRay(<128,128,52>, <128,128,20>, [3, 2, 3, 1])));
        llSay(0, "unknown_option_pair " + Dump(llCastRay(<128,128,52>, <128,128,20>, [99, 5, 3, 2])));
    }
}
