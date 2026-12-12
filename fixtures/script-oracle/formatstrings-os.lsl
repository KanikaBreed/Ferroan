default
{
    state_entry()
    {
        float third = 1.0 / 3.0;
        llSay(0, "plain|" + osFormatString("value: {0}", ["hello"]));
        llSay(0, "swap|" + osFormatString("{1} before {0}", ["a", "b"]));
        llSay(0, "int|" + osFormatString("{0}", [42]));
        llSay(0, "int-neg|" + osFormatString("n{0}", [-7]));
        llSay(0, "float|" + osFormatString("{0}", [0.1]));
        llSay(0, "float-third|" + osFormatString("{0}", [third]));
        llSay(0, "float-wide|" + osFormatString("{0}", [1234.5677]));
        llSay(0, "float-f2|" + osFormatString("{0:F2}", [2.5]));
        llSay(0, "float-custom|" + osFormatString("{0:0.000}", [1.5]));
        llSay(0, "align|" + osFormatString("{0,8}|{0,-8}", [12]));
        llSay(0, "hex|" + osFormatString("{0:X}|{0:X4}", [255]));
        llSay(0, "escapes|" + osFormatString("{{not a hole}} {0}", ["x"]));
        llSay(0, "str-spec|" + osFormatString("{0:F2}", ["abc"]));
        llSay(0, "empty-spec|" + osFormatString("{0:}", [5]));
        llSay(0, "vector|" + osFormatString("{0}", [<1.5, 2, 3>]));
        llSay(0, "rotation|" + osFormatString("{0}", [ZERO_ROTATION]));
        llSay(0, "key|" + osFormatString("{0}", [(key)"34881111-2222-3333-4444-555555555555"]));
        llSay(0, "mixed|" + osFormatString("{2}|{0}:{1}|{2}", ["s", 7, 2.5]));
        llSay(0, "noholes|" + osFormatString("plain text", ["unused"]));
        llSay(0, "done");
    }
}
