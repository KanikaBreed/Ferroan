default
{
    state_entry()
    {
        llSay(0, "pen " + osMovePen("", 0, 0));
        llSay(0, "pen-negative " + osMovePen("", -12, -34));
        llSay(0, "pen-large " + osMovePen("", 2147483647, -2147483647));
        llSay(0, "pen-carried " + osMovePen("base ", 5, 6));
        llSay(0, "pen-chain " + osDrawLine(osMovePen("", 1, 2), 3, 4));
        llSay(0, "text " + osDrawText("", "hello"));
        llSay(0, "text-carried " + osDrawText("base ", "pen at 5,6"));
        llSay(0, "text-chain " + osDrawText(osMovePen("", 1, 2), "after move"));
        llSay(0, "ellipse " + osDrawEllipse("", 10, 20));
        llSay(0, "ellipse-negative " + osDrawEllipse("", -10, -20));
        llSay(0, "ellipse-large " + osDrawEllipse("", 2147483647, 1000000));
        llSay(0, "filled-ellipse " + osDrawFilledEllipse("", 10, 20));
        llSay(0, "filled-ellipse-negative " + osDrawFilledEllipse("", -10, -20));
        llSay(0, "filled-ellipse-large " + osDrawFilledEllipse("", 2147483647, 1000000));
        llSay(0, "rectangle " + osDrawRectangle("", 10, 20));
        llSay(0, "rectangle-negative " + osDrawRectangle("", -10, -20));
        llSay(0, "rectangle-large " + osDrawRectangle("", 2147483647, 1000000));
        llSay(0, "filled-rectangle " + osDrawFilledRectangle("", 10, 20));
        llSay(0, "filled-rectangle-negative " + osDrawFilledRectangle("", -10, -20));
        llSay(0, "filled-rectangle-large " + osDrawFilledRectangle("", 2147483647, 1000000));
        llSay(0, "image " + osDrawImage("", 10, 20, "http://example.test/a.png"));
        llSay(0, "image-negative " + osDrawImage("", -10, -20, "b.png"));
        llSay(0, "image-large " + osDrawImage("", 2147483647, 1000000, "c.png"));
        llSay(0, "image-carried " + osDrawImage("base ", 1, 2, "d.png"));
    }
}
