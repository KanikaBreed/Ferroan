// P4.19e's sender: in the root prim, it messages the child prim (link 2).
default
{
    state_entry()
    {
        llSay(0, "sender entry");
    }
    touch_start(integer num_detected)
    {
        llMessageLinked(2, 42, "hello", "42424242-4242-4242-4242-424242424242");
        llSay(0, "sender sent");
    }
    link_message(integer sender_num, integer num, string str, key id)
    {
        llSay(0, "sender got " + (string)sender_num + " " + (string)num + " " + str + " " + (string)id);
    }
}
