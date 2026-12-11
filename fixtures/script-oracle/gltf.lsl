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
        llSay(0, "get0 " + llGetRenderMaterial(0) + " " + llGetRenderMaterial(1));
        llSay(0, "oor " + llGetRenderMaterial(6) + " " + llGetRenderMaterial(-2));
        llSay(0, "byname " + SM("Q505Mat", 0));
        llSay(0, "allsides " + llGetRenderMaterial(ALL_SIDES));
        llSay(0, "f1nil " + llGetRenderMaterial(1));
        llSay(0, "bykey " + SM("00000000-0000-0000-0000-0000505000a2", 1));
        llSay(0, "allset " + ALL("Q505Mat"));
        llSay(0, "clear0 " + SM("00000000-0000-0000-0000-000000000000", 0));
        llSay(0, "afterclear " + READALL());
        llSay(0, "restore0 " + SM("Q505Mat", 0));
        llSay(0, "islink " + (string)llIsLinkGLTFMaterial(LINK_THIS, 0) + " " + (string)llIsLinkGLTFMaterial(LINK_THIS, ALL_SIDES));
        llSay(0, "isset " + (string)llIsLinkGLTFMaterial(LINK_SET, 0));
        llSay(0, "isoor " + (string)llIsLinkGLTFMaterial(LINK_THIS, 6));
        llSay(0, "ovrall " + OVRL(LINK_THIS, ALL_SIDES, [OVERRIDE_GLTF_BASE_COLOR_FACTOR, <0.125, 0.25, 0.5>]));
        llSay(0, "ovrone " + OVRL(LINK_THIS, 1, [OVERRIDE_GLTF_BASE_COLOR_FACTOR, <0.5, 0.25, 0.75>]));
        llSay(0, "ovrunset " + OVRL(LINK_THIS, 2, [OVERRIDE_GLTF_BASE_COLOR_FACTOR, ""]));
        llSay(0, "matclear3 " + SM("00000000-0000-0000-0000-000000000000", 3));
        llSay(0, "ovrnomat3 " + OVRL(LINK_THIS, 3, [OVERRIDE_GLTF_BASE_COLOR_FACTOR, <0.25, 0.5, 0.75>]));
        llSay(0, "remat4 " + SM("Q505Mat", 4));
        llSay(0, "unset4 " + OVRL(LINK_THIS, 4, [OVERRIDE_GLTF_BASE_COLOR_FACTOR, ""]));
    }
}
