// P4.F2.6 (Q360): llJsonGetValue of a lone \ud800 escape stops the script.
default
{
    state_entry()
    {
        llSay(0, "before");
        string v = llJsonGetValue("\"\\ud800\"", []);
    }
}