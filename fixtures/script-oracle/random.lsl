string typeName(integer t)
{
    if (t == 1) return "int";
    if (t == 2) return "float";
    if (t == 4) return "key";
    return "type" + (string)t;
}

integer keyShape(string s)
{
    if (llStringLength(s) != 36) return 0;
    list hex = ["0", "1", "2", "3", "4", "5", "6", "7", "8", "9", "a", "b", "c", "d", "e", "f"];
    list variant = ["8", "9", "a", "b"];
    integer i = 0;
    for (; i < 36; i = i + 1)
    {
        string c = llGetSubString(s, i, i);
        if (i == 8 || i == 13 || i == 18 || i == 23)
        {
            if (c != "-") return 0;
        }
        else if (i == 14)
        {
            // The pin's key is a version-4 GUID: character 15 is 4.
            if (c != "4") return 0;
        }
        else if (i == 19)
        {
            // The variant digit is 8, 9, a or b.
            if (llListFindList(variant, [c]) < 0) return 0;
        }
        else if (llListFindList(hex, [c]) < 0)
        {
            return 0;
        }
    }
    return 1;
}

default
{
    state_entry()
    {
        string verdicts = "";
        float f0 = llFrand(0.0);
        string v0 = "nonzero";
        if (f0 == 0.0) v0 = "zero";
        verdicts = verdicts + "frand0 " + typeName(llGetListEntryType([f0], 0)) + " " + v0 + "\n";
        float f1 = llFrand(5.0);
        string v1 = "out";
        if (f1 >= 0.0 && f1 <= 5.0) v1 = "in";
        verdicts = verdicts + "frandpos " + typeName(llGetListEntryType([f1], 0)) + " " + v1 + "\n";
        float f2 = llFrand(-5.0);
        string v2 = "out";
        if (f2 <= 0.0 && f2 >= -5.0) v2 = "in";
        verdicts = verdicts + "frandneg " + typeName(llGetListEntryType([f2], 0)) + " " + v2 + "\n";
        key k = llGenerateKey();
        string v3 = "bad";
        if (keyShape((string)k)) v3 = "ok";
        verdicts = verdicts + "key " + typeName(llGetListEntryType([k], 0)) + " " + v3 + "\n";
        integer i0 = iwIntRand(0);
        string v4 = "nonzero";
        if (i0 == 0) v4 = "zero";
        verdicts = verdicts + "intrand0 " + typeName(llGetListEntryType([i0], 0)) + " " + v4 + "\n";
        integer i1 = iwIntRand(100);
        string v5 = "out";
        if (i1 >= 0 && i1 <= 100) v5 = "in";
        verdicts = verdicts + "intrandpos " + typeName(llGetListEntryType([i1], 0)) + " " + v5 + "\n";
        integer i2 = iwIntRand(-100);
        string v6 = "out";
        if (i2 <= 0 && i2 >= -100) v6 = "in";
        verdicts = verdicts + "intrandneg " + typeName(llGetListEntryType([i2], 0)) + " " + v6 + "\n";
        integer iMax = iwIntRand(2147483647);
        string vMax = "out";
        if (iMax >= 0 && iMax <= 2147483646) vMax = "in";
        verdicts = verdicts + "intrandmax " + typeName(llGetListEntryType([iMax], 0)) + " " + vMax + "\n";
        integer iMin = iwIntRand(-2147483648);
        string vMin = "out";
        if (iMin <= 0 && iMin >= -2147483646) vMin = "in";
        verdicts = verdicts + "intrandmin " + typeName(llGetListEntryType([iMin], 0)) + " " + vMin + "\n";
        integer e1 = iwIntRandRange(7, 7);
        string v7 = "ne";
        if (e1 == 7) v7 = "eq";
        verdicts = verdicts + "intrandequal " + typeName(llGetListEntryType([e1], 0)) + " " + v7 + "\n";
        integer r1 = iwIntRandRange(9, 3);
        string v8 = "out";
        if (r1 >= 3 && r1 <= 9) v8 = "in";
        verdicts = verdicts + "intrandrev " + typeName(llGetListEntryType([r1], 0)) + " " + v8 + "\n";
        integer n1 = iwIntRandRange(-5, 5);
        string v9 = "out";
        if (n1 >= -5 && n1 <= 5) v9 = "in";
        verdicts = verdicts + "intrandnorm " + typeName(llGetListEntryType([n1], 0)) + " " + v9 + "\n";
        integer w = iwIntRandRange(-2147483648, 2147483647);
        string v10 = "ne";
        if (w == -2147483648) v10 = "eq";
        verdicts = verdicts + "intrandwrap " + typeName(llGetListEntryType([w], 0)) + " " + v10 + "\n";
        float e2 = iwFrandRange(2.5, 2.5);
        string v11 = "ne";
        if (e2 == 2.5) v11 = "eq";
        verdicts = verdicts + "frangequal " + typeName(llGetListEntryType([e2], 0)) + " " + v11 + "\n";
        float r2 = iwFrandRange(4.5, 1.5);
        string v12 = "out";
        if (r2 >= 1.5 && r2 <= 4.5) v12 = "in";
        verdicts = verdicts + "frangerev " + typeName(llGetListEntryType([r2], 0)) + " " + v12 + "\n";
        float n2 = iwFrandRange(-1.5, 2.5);
        string v13 = "out";
        if (n2 >= -1.5 && n2 <= 2.5) v13 = "in";
        // The last line carries no "\n", so the message is the sixteen
        // lines joined exactly as the SLua twin's table.concat makes it.
        verdicts = verdicts + "franorm " + typeName(llGetListEntryType([n2], 0)) + " " + v13;
        llSay(0, verdicts);
    }
}