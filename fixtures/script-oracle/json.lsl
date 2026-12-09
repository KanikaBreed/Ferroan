// JSON getters (P4.F2.6, Q360). One llSay line per case, in order.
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

// A list as text: n<length>, then " <type>:<value>" per element.
// The type is llGetListEntryType (1 integer, 2 float, 3 string);
// the value is llList2String, six digits for a float.
string show(list v)
{
    integer n = llGetListLength(v);
    string s = "n" + (string)n;
    integer i;
    for (i = 0; i < n; i++)
    {
        s = s + " " + (string)llGetListEntryType(v, i) + ":" + llList2String(v, i);
    }
    return s;
}

default
{
    state_entry()
    {
        llSay(0, "g01 " + llJsonGetValue("true", []));
        llSay(0, "g02 " + llJsonGetValue("{\"greeting\": \"hello\"}", ["greeting"]));
        llSay(0, "g03 " + llJsonGetValue("[10, 20, 30]", [1]));
        llSay(0, "g04 " + llJsonGetValue("{ \"a\" : {\"b\" : 1} }", ["a"]));
        llSay(0, "g05 " + llJsonGetValue("[10, 20.50, 1e2]", [1]));
        llSay(0, "g06 " + llJsonGetValue("[10]", ["a"]));
        llSay(0, "g07 " + llJsonGetValue("{\"a\": 1}", [0]));
        llSay(0, "g08 " + llJsonGetValue(llChar(65279) + "{\"a\": [1, 2]}", ["a", 1]));
        llSay(0, "g09 " + llJsonGetValue("{\"a\": 1}", ["b"]));
        llSay(0, "g10 " + llJsonGetValue("[10]", [5]));
        llSay(0, "g11 " + llJsonGetValue("[10]", [-1]));
        llSay(0, "g12 " + llJsonGetValue("{\"a\": 1, \"a\": 2}", ["a"]));
        llSay(0, "g13 " + llJsonGetValue("True", []));
        llSay(0, "t01 " + llJsonValueType("{\"a\": 1}", []));
        llSay(0, "t02 " + llJsonValueType("[1]", []));
        llSay(0, "t03 " + llJsonValueType("5", []));
        llSay(0, "t04 " + llJsonValueType("\"abc\"", []));
        llSay(0, "t05 " + llJsonValueType("true", []));
        llSay(0, "t06 " + llJsonValueType("false", []));
        llSay(0, "t07 " + llJsonValueType("null", []));
        llSay(0, "t08 " + llJsonValueType("{\"a\": 1}", ["b"]));
        llSay(0, "t09 " + llJsonValueType("\"\\ud800\"", []));
        llSay(0, "d01 " + llJsonGetValue(deep(64), zeros(64)));
        llSay(0, "d02 " + llJsonGetValue(deep(65), zeros(65)));
        llSay(0, "d03 " + llJsonValueType(deep(65), zeros(65)));
        llSay(0, "d04 " + show(llJson2List(deep(65))));
        llSay(0, "j01 " + show(llJson2List("")));
        llSay(0, "j02 " + show(llJson2List("not json")));
        llSay(0, "j03 " + show(llJson2List("[1, 1.0]")));
        llSay(0, "j04 " + show(llJson2List("[3000000000]")));
        llSay(0, "j05 " + show(llJson2List("[1e2]")));
        llSay(0, "j06 " + show(llJson2List("[12345678901234567890]")));
        llSay(0, "j07 " + show(llJson2List("{\"a\": 1, \"b\": \"two\"}")));
        llSay(0, "j08 " + show(llJson2List("[1, [2, 3], {\"b\": 4}]")));
        llSay(0, "j09 " + show(llJson2List("true")));
    }
}