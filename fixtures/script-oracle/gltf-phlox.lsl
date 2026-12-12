string GLGO(integer link, integer face)
{
    return llDumpList2String(llGetLinkGLTFOverrides(link, face), "|");
}

string GMO(integer face)
{
    return llGetMaterialOverride(face, []);
}

string READALL()
{
    integer f = 0;
    string s = "";
    for (f = 0; f < llGetNumberOfSides(); f = f + 1)
    {
        s = s + " " + llGetRenderMaterial(f);
    }
    return s;
}

string RM(string m)
{
    llRenderMaterial(m);
    return READALL();
}

string UNRES()
{
    llSetRenderMaterial("no-such-material", 0);
    return llGetRenderMaterial(0);
}

string BADP()
{
    return (string)llSetLinkGLTFOverrides(LINK_ROOT, 0, ["not-an-int", <1,2,3>]);
}

default
{
    state_entry()
    {
        llSay(0, "glgoseed " + GLGO(2, 0));
        llSay(0, "glgobreak " + GLGO(LINK_SET, ALL_SIDES));
        llSay(0, "glgone " + GLGO(2, 5));
        llSay(0, "glgononmap " + GLGO(2, 1));
        llSay(0, "renderall " + RM("Q505Mat"));
        llSay(0, "glgonull " + GLGO(LINK_SET, ALL_SIDES));
        llSay(0, "ovrset " + (string)llSetLinkGLTFOverrides(LINK_ROOT, 0, [OVERRIDE_GLTF_BASE_COLOR_FACTOR, <0.5, 0.25, 0.75>, OVERRIDE_GLTF_EMISSIVE_FACTOR, <0.125, 0.25, 0.5>, OVERRIDE_GLTF_METALLIC_FACTOR, 0.0625, OVERRIDE_GLTF_ROUGHNESS_FACTOR, 0.75, OVERRIDE_GLTF_BASE_ALPHA_MODE, 2, OVERRIDE_GLTF_BASE_ALPHA_MASK, 0.5, OVERRIDE_GLTF_BASE_DOUBLE_SIDED, 1]));
        llSay(0, "ovrface " + (string)llSetLinkGLTFOverrides(LINK_ROOT, 99, [OVERRIDE_GLTF_BASE_COLOR_FACTOR, <0.5, 0.25, 0.75>]));
        llSay(0, "ovrempty " + (string)llSetLinkGLTFOverrides(LINK_ROOT, 0, []));
        llSay(0, "ovrclamp " + (string)llSetLinkGLTFOverrides(LINK_ROOT, 2, [OVERRIDE_GLTF_METALLIC_FACTOR, 4.0, OVERRIDE_GLTF_ROUGHNESS_FACTOR, -1.0, OVERRIDE_GLTF_BASE_COLOR_FACTOR, <5.0, -2.0, 0.5>]));
        llSay(0, "ovrbadtype " + (string)llSetLinkGLTFOverrides(LINK_ROOT, 2, [OVERRIDE_GLTF_METALLIC_FACTOR, 0.5, OVERRIDE_GLTF_METALLIC_FACTOR, "x"]));
        llSay(0, "ovrbadmode " + (string)llSetLinkGLTFOverrides(LINK_ROOT, 3, [OVERRIDE_GLTF_BASE_ALPHA_MODE, 7]));
        llSay(0, "gmostored " + GMO(0));
        llSay(0, "gmonone " + GMO(1));
        llSay(0, "gmoalias " + GMO(256));
        llSay(0, "gmoall " + GMO(ALL_SIDES));
        llSay(0, "glgoparsed " + GLGO(LINK_ROOT, 0));
        llSay(0, "glgoalias " + GLGO(LINK_ROOT, 256));
        llSay(0, "unres " + UNRES());
        llSay(0, "badparam " + BADP());
        llSay(0, "ovrkeyclear " + (string)llSetLinkGLTFOverrides(LINK_ROOT, 0, [OVERRIDE_GLTF_BASE_COLOR_FACTOR, (key)""]));
    }
}
