// == state-change ==
default {
    state_entry() {
        llListen(7, "", NULL_KEY, "");
        llSay(0, "entry");
        llSleep(30.0);
    }
    touch_start(integer n) {
        llSay(0, "touched");
        state quiet;
    }
    state_exit() {
        llSay(0, "exit");
    }
}
state quiet {
    state_entry() {
        llSay(0, "quiet");
    }
}
// == timer ==
default {
    state_entry() {
        llListen(7, "", NULL_KEY, "");
        llSetTimerEvent(0.2);
        llSay(0, "entry");
    }
    timer() {
        llSay(0, "tick");
    }
    listen(integer c, string n, key k, string m) {
        if (m == "d:keep") state withtimer;
        else if (m == "d:drop") state notimer;
    }
}
state withtimer {
    state_entry() {
        llListen(7, "", NULL_KEY, "");
        llSay(0, "withtimer");
    }
    timer() {
        llSay(0, "tick");
    }
    listen(integer c, string n, key k, string m) {
        if (m == "d:drop") state notimer;
    }
}
state notimer {
    state_entry() {
        llSay(0, "notimer");
    }
}
// == globals-reset ==
integer gCount;
default {
    state_entry() {
        llSay(0, "entry g " + (string)gCount);
        llListen(7, "", NULL_KEY, "");
    }
    listen(integer c, string n, key k, string m) {
        if (m == "d:set") {
            gCount = 42;
            llSay(0, "set 42");
        } else if (m == "d:go") {
            llSay(0, "busy");
            llSleep(1.0);
            llResetScript();
        }
    }
    touch_start(integer n) {
        llSay(0, "touched");
    }
}
// == reset-storm ==
default {
    state_entry() {
        llSay(0, "entry");
        llListen(7, "", NULL_KEY, "");
    }
    listen(integer c, string n, key k, string m) {
        if (m == "d:reset") llResetScript();
    }
}
