// JSON setters (P4.F2.7, Q361). One llSay line per case, in order.
// The helpers are top-level functions and each loop variable is
// declared before its for: Phlox's grammar takes event definitions
// only in a state block, and a for-init is an expression, not a
// declaration (grammar/LSL.g: stateBlockContent, funcDef, forStmt).

// A document with d nested arrays around 1.
string deep(integer d)
{
    string s = "1";
    integer i;
    for (i = 0; i < d; i++)
    {
        s = "[" + s + "]";
    }
    return s;
}

// A specifier list of n integer zeros.
list zeros(integer n)
{
    list s = [];
    integer i;
    for (i = 0; i < n; i++)
    {
        s = s + [0];
    }
    return s;
}

default
{
    state_entry()
    {
        key k = "12345678-1234-1234-1234-123456789abc";
        llSay(0, "s01 " + llJsonSetValue("{}", [], "x"));
        llSay(0, "s02 " + llJsonSetValue("", [0], "x"));
        llSay(0, "s03 " + llJsonSetValue("", ["a"], "x"));
        llSay(0, "s04 " + llJsonSetValue("{\"a\": 1}", ["a"], "x"));
        llSay(0, "s05 " + llJsonSetValue("{\"b\": 1, \"a\": 2}", ["c"], "x"));
        llSay(0, "s06 " + llJsonSetValue("{\"b\": 1, \"a\": 2}", ["b"], "x"));
        llSay(0, "s07 " + llJsonSetValue("{\"a\": 1, \"a\": 2}", ["a"], "x"));
        llSay(0, "s08 " + llJsonSetValue("[10, 20, 30]", [1], "x"));
        llSay(0, "s09 " + llJsonSetValue("[10, 20, 30]", [3], "x"));
        llSay(0, "s10 " + llJsonSetValue("[10, 20, 30]", [JSON_APPEND], "x"));
        llSay(0, "s11 " + llJsonSetValue("[10, 20, 30]", [5], "x"));
        llSay(0, "s12 " + llJsonSetValue("[10, 20, 30]", [1], JSON_DELETE));
        llSay(0, "s13 " + llJsonSetValue("{\"a\": 1, \"b\": 2}", ["a"], JSON_DELETE));
        llSay(0, "s14 " + llJsonSetValue("{\"a\": 1}", ["b"], JSON_DELETE));
        llSay(0, "s15 " + llJsonSetValue("{\"a\": {\"b\": 1}}", ["a", "b"], "x"));
        llSay(0, "s16 " + llJsonSetValue("{\"a\": 5}", ["a", 0], "x"));
        llSay(0, "s17 " + llJsonSetValue("[10, 20]", ["0"], "x"));
        llSay(0, "s18 " + llJsonSetValue("[10, 20]", [2.0], "x"));
        llSay(0, "s19 " + llJsonSetValue("[10, 20]", [-1.0], "x"));
        llSay(0, "s20 " + llJsonSetValue("[10, 20]", [2.5], "x"));
        llSay(0, "s21 " + llJsonSetValue("{\"a\": 1}", [2.5], "x"));
        llSay(0, "s22 " + llJsonSetValue("{\"k\": 1.50, \"s\": \" a \"}", ["j"], "x"));
        llSay(0, "s23 " + llJsonSetValue("{\"k\": \"\\u0041\"}", ["j"], "x"));
        llSay(0, "s24 " + llJsonSetValue("{\"\\u0041\": 1}", ["j"], "x"));
        llSay(0, "s25 " + llJsonSetValue(llChar(65279) + "{\"a\": 1}", ["b"], "x"));
        llSay(0, "s26 " + llJsonSetValue("not json", [0], "x"));
        llSay(0, "s27 " + llJsonSetValue(deep(65), zeros(65), "x"));
        llSay(0, "s28 " + llJsonSetValue("[" + llGetSubString(llChar(128512), 0, 0) + "]", [0], "x"));
        llSay(0, "s29 " + llJsonSetValue("", [0], "42"));
        llSay(0, "s30 " + llJsonSetValue("", [0], " x "));
        llSay(0, "s31 " + llJsonSetValue("", [0], " 42 "));
        llSay(0, "s32 " + llJsonSetValue("", [0], JSON_TRUE));
        llSay(0, "s33 " + llJsonSetValue("", [0, 0], "{\"a\": 1}"));
        llSay(0, "s34 " + llJsonSetValue("[10]", [-1], JSON_DELETE));
        llSay(0, "s35 " + llJsonSetValue("", [0], "a\"b\\c\td"));
        llSay(0, "s36 " + llJsonSetValue("{\"a\": 1}", [k], "x"));
        llSay(0, "s37 " + llJsonSetValue("[[1, 2], [3, 4]]", [0, 1], "x"));
        llSay(0, "s38 " + llJsonSetValue("[10, 20]", [" 1 "], "x"));
        llSay(0, "s39 " + llJsonSetValue("{\"a\": 1}", [2], "x"));
        llSay(0, "s40 " + llJsonGetValue("{\"12345678-1234-1234-1234-123456789abc\": 1}", [k]));
        llSay(0, "s41 " + llJsonValueType("{\"12345678-1234-1234-1234-123456789abc\": 1}", [k]));
        llSay(0, "s42 " + llJsonSetValue("{\"a\": 0}", ["a"], "\"q\""));
        llSay(0, "s43 " + llJsonSetValue("{}", [<1, 2.5, -3>], "x"));
        llSay(0, "s44 " + llJsonSetValue("", [<1, 2.5, -3>], "x"));
        llSay(0, "s45 " + llJsonSetValue("{}", [<0, 0, 0, 1>], "x"));
        llSay(0, "s46 " + llJsonSetValue("", [<0, 0, 0, 1>], "x"));
        llSay(0, "s47 " + llJsonSetValue("{}", [(float)"1e999"], "x"));
        llSay(0, "s48 " + llJsonSetValue("{}", [(float)"-1e999"], "x"));
        llSay(0, "L01 " + llList2Json(JSON_ARRAY, [1, 2.5, "hi", JSON_NULL]));
        llSay(0, "L02 " + llList2Json(JSON_ARRAY, []));
        llSay(0, "L03 " + llList2Json(JSON_OBJECT, ["a", 1, "b", "two"]));
        llSay(0, "L04 " + llList2Json(JSON_OBJECT, []));
        llSay(0, "L05 " + llList2Json(JSON_OBJECT, ["a", 1, "b"]));
        llSay(0, "L06 " + llList2Json(JSON_OBJECT, [1, "x"]));
        llSay(0, "L07 " + llList2Json("array", [1]));
        llSay(0, "L08 " + llList2Json(JSON_ARRAY, [1.0 / 3.0]));
        llSay(0, "L09 " + llList2Json(JSON_ARRAY, [1e9]));
        llSay(0, "L10 " + llList2Json(JSON_ARRAY, [-0.0]));
        llSay(0, "L11 " + llList2Json(JSON_ARRAY, [llSqrt(-1.0)]));
        llSay(0, "L12 " + llList2Json(JSON_ARRAY, [llPow(0.0, -1.0)]));
        llSay(0, "L13 " + llList2Json(JSON_ARRAY, [0.0 - llPow(0.0, -1.0)]));
        llSay(0, "L14 " + llList2Json(JSON_ARRAY, ["  hi  "]));
        llSay(0, "L15 " + llList2Json(JSON_ARRAY, [" true ", JSON_FALSE]));
        llSay(0, "L16 " + llList2Json(JSON_ARRAY, ["42"]));
        llSay(0, "L17 " + llList2Json(JSON_ARRAY, ["[1, 2]", "{\"a\": 1}", "\"x\""]));
        llSay(0, "L18 " + llList2Json(JSON_ARRAY, [<1, 2.5, -3>]));
        llSay(0, "L19 " + llList2Json(JSON_ARRAY, [<123456.789, 0.0234375, 0.0078125>]));
        llSay(0, "L20 " + llList2Json(JSON_ARRAY, [<0, 0, 0, 1>]));
        llSay(0, "L21 " + llList2Json(JSON_ARRAY, [k]));
        llSay(0, "L22 " + llList2Json(JSON_OBJECT, [k, "v"]));
        llSay(0, "L23 " + llList2Json(JSON_OBJECT, ["a", "[1]"]));
        llSay(0, "L24 " + llList2Json(JSON_ARRAY, [NULL_KEY]));
    }
}