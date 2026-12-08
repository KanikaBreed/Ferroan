// == parked ==
default {
    state_entry() {
        llSay(0, "ask");
        string n = iwGetAgentData("5a5a5a5a-0000-4000-8000-00000000a270", DATA_NAME);
        llSay(0, "got [" + n + "]");
        llSay(0, "done");
    }
}
// == deadline-first ==
default {
    state_entry() {
        string a = iwGetAgentData("5a5a5a5a-0000-4000-8000-00000000a270", DATA_NAME);
        llSay(0, "T1 [" + a + "]");
        string b = iwGetAgentData("5a5a5a5a-0000-4000-8000-00000000b270", DATA_NAME);
        llSay(0, "T2 [" + b + "]");
        llSay(0, "done");
    }
}
// == async-0 ==
key gQuery = NULL_KEY;
default {
    state_entry() {
        gQuery = llRequestUsername("5a5a5a5a-0000-4000-8000-00000000c270");
        if (gQuery != NULL_KEY) llSay(0, "ask 0 key");
        else llSay(0, "ask 0 null");
    }
    dataserver(key query_id, string data) {
        if (query_id == gQuery) llSay(0, "ds 0 " + data);
    }
}
// == async-1 ==
key gQuery = NULL_KEY;
default {
    state_entry() {
        gQuery = llRequestUsername("5a5a5a5a-0000-4000-8000-00000000d270");
        if (gQuery != NULL_KEY) llSay(0, "ask 1 key");
        else llSay(0, "ask 1 null");
    }
    dataserver(key query_id, string data) {
        if (query_id == gQuery) llSay(0, "ds 1 " + data);
    }
}
// == async-2 ==
key gQuery = NULL_KEY;
default {
    state_entry() {
        gQuery = llRequestUsername("5a5a5a5a-0000-4000-8000-00000000e270");
        if (gQuery != NULL_KEY) llSay(0, "ask 2 key");
        else llSay(0, "ask 2 null");
    }
    dataserver(key query_id, string data) {
        if (query_id == gQuery) llSay(0, "ds 2 " + data);
    }
}
// == async-3 ==
key gQuery = NULL_KEY;
default {
    state_entry() {
        gQuery = llRequestUsername("5a5a5a5a-0000-4000-8000-00000000f270");
        if (gQuery != NULL_KEY) llSay(0, "ask 3 key");
        else llSay(0, "ask 3 null");
    }
    dataserver(key query_id, string data) {
        if (query_id == gQuery) llSay(0, "ds 3 " + data);
    }
}
// == async-4 ==
key gQuery = NULL_KEY;
default {
    state_entry() {
        gQuery = llRequestUsername("5a5a5a5a-0000-4000-8000-00000000a271");
        if (gQuery != NULL_KEY) llSay(0, "ask 4 key");
        else llSay(0, "ask 4 null");
    }
    dataserver(key query_id, string data) {
        if (query_id == gQuery) llSay(0, "ds 4 " + data);
    }
}
// == async-5 ==
key gQuery = NULL_KEY;
default {
    state_entry() {
        gQuery = llRequestUsername("5a5a5a5a-0000-4000-8000-00000000b271");
        if (gQuery != NULL_KEY) llSay(0, "ask 5 key");
        else llSay(0, "ask 5 null");
    }
    dataserver(key query_id, string data) {
        if (query_id == gQuery) llSay(0, "ds 5 " + data);
    }
}
// == async-6 ==
key gQuery = NULL_KEY;
default {
    state_entry() {
        gQuery = llRequestUsername("5a5a5a5a-0000-4000-8000-00000000c271");
        if (gQuery != NULL_KEY) llSay(0, "ask 6 key");
        else llSay(0, "ask 6 null");
    }
    dataserver(key query_id, string data) {
        if (query_id == gQuery) llSay(0, "ds 6 " + data);
    }
}
// == async-7 ==
key gQuery = NULL_KEY;
default {
    state_entry() {
        gQuery = llRequestUsername("5a5a5a5a-0000-4000-8000-00000000d271");
        if (gQuery != NULL_KEY) llSay(0, "ask 7 key");
        else llSay(0, "ask 7 null");
    }
    dataserver(key query_id, string data) {
        if (query_id == gQuery) llSay(0, "ds 7 " + data);
    }
}
