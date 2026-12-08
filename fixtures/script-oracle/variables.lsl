integer gi;
float gf;
string gs;
key gk;
vector gv;
rotation gr;
list gl;

report(string where)
{
    llSay(0, where + " gi " + (string)gi);
    llSay(0, where + " gf " + (string)gf);
    llSay(0, where + " gs " + (string)gs);
    llSay(0, where + " gk " + (string)gk);
    llSay(0, where + " gv " + (string)gv);
    llSay(0, where + " gr " + (string)gr);
    llSay(0, where + " gl " + llDumpList2String(gl, "|"));
}

default
{
    state_entry() { llSay(0, "entry"); }
    changed(integer n) { report("default"); }
}

state two
{
    state_entry() { llSay(0, "entry two"); }
    changed(integer n) { report("two"); }
}
