// P4.5's detect script: what a touch carries and what a link message carries.
default
{
    touch_start(integer num_detected)
    {
        llSay(0, "touch key " + llDetectedKey(0));
        llSay(0, "touch owner " + llDetectedOwner(0));
        llSay(0, "touch linknum " + (string)llDetectedLinkNumber(0));
        llSay(0, "touch face " + (string)llDetectedTouchFace(0));
        llSay(0, "touch st " + (string)llDetectedTouchST(0));
        llSay(0, "touch uv " + (string)llDetectedTouchUV(0));
        llMessageLinked(LINK_SET, 257, "detect", NULL_KEY);
    }
    link_message(integer sender_num, integer num, string str, key id)
    {
        llSay(0, "link face " + (string)llDetectedTouchFace(0));
        llSay(0, "link st " + (string)llDetectedTouchST(0));
        llSay(0, "link uv " + (string)llDetectedTouchUV(0));
        llSay(0, "link key " + llDetectedKey(0));
        llSay(0, "link owner " + llDetectedOwner(0));
        llSay(0, "link linknum " + (string)llDetectedLinkNumber(0));
    }
}
