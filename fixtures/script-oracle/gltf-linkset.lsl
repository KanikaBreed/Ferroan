string LRM(integer link, string m, integer f)
{
    llSetLinkRenderMaterial(link, m, f);
    return "done";
}

string SM(string m, integer f)
{
    llSetRenderMaterial(m, f);
    return llGetRenderMaterial(f);
}

string READALL()
{
    integer f = 0;
    string s = "";
    for (f = 0; f < 6; f = f + 1)
    {
        s = s + " " + llGetRenderMaterial(f);
    }
    return s;
}

string ALL(string m)
{
    llSetRenderMaterial(m, ALL_SIDES);
    return READALL();
}

string OVRL(integer link, integer face, list params)
{
    llSetLinkGLTFOverrides(link, face, params);
    return "done";
}

default
{
    state_entry()
    {
        llSay(0, "isset " + (string)llIsLinkGLTFMaterial(LINK_SET, 0));
        llSay(0, "childempty " + (string)llIsLinkGLTFMaterial(2, 0));
        llSay(0, "setchild " + LRM(2, "Q505Mat", ALL_SIDES));
        llSay(0, "ischild " + (string)llIsLinkGLTFMaterial(2, 0) + " " + (string)llIsLinkGLTFMaterial(2, ALL_SIDES));
        llSay(0, "setset " + LRM(LINK_SET, "00000000-0000-0000-0000-0000505000a2", 0));
        llSay(0, "allother " + (string)llIsLinkGLTFMaterial(LINK_ALL_OTHERS, 0));
        llSay(0, "allchildren " + (string)llIsLinkGLTFMaterial(LINK_ALL_CHILDREN, 0));
        llSay(0, "oor " + (string)llIsLinkGLTFMaterial(99, 0));
        llSay(0, "setoor " + LRM(99, "Q505Mat", 0));
        llSay(0, "ovrchild " + OVRL(2, 0, [OVERRIDE_GLTF_BASE_COLOR_FACTOR, <0.5, 0.25, 0.75>]));
        llSay(0, "ovrroot " + OVRL(1, 0, [OVERRIDE_GLTF_BASE_COLOR_FACTOR, <0.25, 0.5, 0.75>]));
    }
}
