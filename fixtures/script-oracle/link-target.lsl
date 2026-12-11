// P4.19e's target: in the child prim, the prim the sender messages.
default
{
    state_entry()
    {
        llSay(0, "target entry");
    }
    link_message(integer sender_num, integer num, string str, key id)
    {
        llSay(0, "target got " + (string)sender_num + " " + (string)num + " " + str + " " + (string)id);
    }
}
