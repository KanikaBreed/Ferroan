default
{
    state_entry()
    {
        llSay(0, "l2l_normal " + (string)(llList2List([1, 2.5, "x", <4,5,6>, 7.5, "z", 8], 1, 3)));
        llSay(0, "l2l_neg_end " + (string)(llList2List([1, 2.5, "x", <4,5,6>, 7.5, "z", 8], 1, -2)));
        llSay(0, "l2l_inverted " + (string)(llList2List([1, 2.5, "x", <4,5,6>, 7.5, "z", 8], 4, 1)));
        llSay(0, "l2l_neg_start " + (string)(llList2List([1, 2.5, "x", <4,5,6>, 7.5, "z", 8], -3, -1)));
        llSay(0, "dsl_normal " + (string)(llDeleteSubList([1, 2.5, "x", <4,5,6>, 7.5, "z", 8], 2, 4)));
        llSay(0, "dsl_neg_end " + (string)(llDeleteSubList([1, 2.5, "x", <4,5,6>, 7.5, "z", 8], 1, -3)));
        llSay(0, "dsl_inverted " + (string)(llDeleteSubList([1, 2.5, "x", <4,5,6>, 7.5, "z", 8], 4, 1)));
        llSay(0, "ins_zero " + (string)(llListInsertList([1, 2.5, "x", <4,5,6>, 7.5, "z", 8], [0.5], 0)));
        llSay(0, "ins_neg_one " + (string)(llListInsertList([1, 2.5, "x", <4,5,6>, 7.5, "z", 8], [0.5], -1)));
        llSay(0, "ins_past_end " + (string)(llListInsertList([1, 2.5, "x", <4,5,6>, 7.5, "z", 8], [0.5], 9)));
        llSay(0, "ins_past_begin " + (string)(llListInsertList([1, 2.5, "x", <4,5,6>, 7.5, "z", 8], [0.5], -10)));
        llSay(0, "rep_normal " + (string)(llListReplaceList([1, 2.5, "x", <4,5,6>, 7.5, "z", 8], [9.5], 2, 3)));
        llSay(0, "rep_inverted " + (string)(llListReplaceList([1, 2.5, "x", <4,5,6>, 7.5, "z", 8], ["r"], 4, 1)));
        llSay(0, "rep_neg_end " + (string)(llListReplaceList([1, 2.5, "x", <4,5,6>, 7.5, "z", 8], [9.5], 1, -3)));
        llSay(0, "rep_inverted_neg " + (string)(llListReplaceList([1, 2.5, "x", <4,5,6>, 7.5, "z", 8], ["r"], 4, -10)));
        llSay(0, "rep_past_end " + (string)(llListReplaceList([1, 2.5, "x", <4,5,6>, 7.5, "z", 8], [9.5], 5, 9)));
        llSay(0, "rep_start_past " + (string)(llListReplaceList([1, 2.5, "x", <4,5,6>, 7.5, "z", 8], [9.5], 9, 12)));
        llSay(0, "rep_inverted_past " + (string)(llListReplaceList([1, 2.5, "x", <4,5,6>, 7.5, "z", 8], ["r"], 9, 1)));
        llSay(0, "rep_end_intmax " + (string)(llListReplaceList([1, 2.5, "x", <4,5,6>, 7.5, "z", 8], [9.5], 2, 2147483647)));
        llSay(0, "str_start_past " + (string)(llList2ListStrided([1, 2.5, "x", <4,5,6>, 7.5, "z", 8], 8, 2, 2)));
        llSay(0, "str_stride_zero " + (string)(llList2ListStrided([1, 2.5, "x", <4,5,6>, 7.5, "z", 8], 0, 6, 0)));
        llSay(0, "str_off_multiple " + (string)(llList2ListStrided([1, 2.5, "x", <4,5,6>, 7.5, "z", 8], 1, 5, 2)));
        llSay(0, "str_neg_end " + (string)(llList2ListStrided([1, 2.5, "x", <4,5,6>, 7.5, "z", 8], 1, -2, 2)));
        llSay(0, "str_neg_start_past " + (string)(llList2ListStrided([1, 2.5, "x", <4,5,6>, 7.5, "z", 8], -10, 6, 2)));
        llSay(0, "str_past_end " + (string)(llList2ListStrided([1, 2.5, "x", <4,5,6>, 7.5, "z", 8], 0, 9, 2)));
        llSay(0, "slice_0 " + (string)(llList2ListSlice([1, 2.5, "x", <4,5,6>, 7.5, "z", 8], 0, -1, 3, 0)));
        llSay(0, "slice_1 " + (string)(llList2ListSlice([1, 2.5, "x", <4,5,6>, 7.5, "z", 8], 0, -1, 3, 1)));
        llSay(0, "slice_2 " + (string)(llList2ListSlice([1, 2.5, "x", <4,5,6>, 7.5, "z", 8], 1, -1, 3, 1)));
        llSay(0, "slice_neg " + (string)(llList2ListSlice([1, 2.5, "x", <4,5,6>, 7.5, "z", 8], 2, -1, 3, -1)));
        llSay(0, "slice_inverted " + (string)(llList2ListSlice([1, 2.5, "x", <4,5,6>, 7.5, "z", 8], 4, 2, 1, 0)));
        llSay(0, "slice_out_high " + (string)(llList2ListSlice([1, 2.5, "x", <4,5,6>, 7.5, "z", 8], 0, -1, 3, 3)));
        llSay(0, "slice_out_low " + (string)(llList2ListSlice([1, 2.5, "x", <4,5,6>, 7.5, "z", 8], 0, -1, 3, -4)));
        llSay(0, "slice_stride_zero " + (string)(llList2ListSlice([1, 2.5, "x", <4,5,6>, 7.5, "z", 8], 0, -1, 0, 0)));
        llSay(0, "l2l_empty_src " + (string)(llList2List([], 1, 3)));
        llSay(0, "dsl_empty_src " + (string)(llDeleteSubList([], 2, 4)));
        llSay(0, "ins_empty_src " + (string)(llListInsertList([1, 2.5, "x", <4,5,6>, 7.5, "z", 8], [], 0)));
        llSay(0, "str_empty_src " + (string)(llList2ListStrided([], 0, 6, 2)));
        llSay(0, "slice_empty_src " + (string)(llList2ListSlice([], 0, -1, 3, 0)));
        llSay(0, "old_twopass " + (string)(osOldList2ListStrided([1, 2.5, "x", <4,5,6>, 7.5, "z", 8], 5, 1, 2)));
        llSay(0, "old_stride_zero_based " + (string)(osOldList2ListStrided([1, 2.5, "x", <4,5,6>, 7.5, "z", 8], 1, 5, 2)));
        llSay(0, "old_stride_zero " + (string)(osOldList2ListStrided([1, 2.5, "x", <4,5,6>, 7.5, "z", 8], 0, 6, 0)));
        llSay(0, "old_neg_stride " + (string)(osOldList2ListStrided([1, 2.5, "x", <4,5,6>, 7.5, "z", 8], 0, 4, -2)));
        llSay(0, "old_equal_ends " + (string)(osOldList2ListStrided([1, 2.5, "x", <4,5,6>, 7.5, "z", 8], 2, 2, 3)));
        llSay(0, "old_past_end " + (string)(osOldList2ListStrided([1, 2.5, "x", <4,5,6>, 7.5, "z", 8], 2, 9, 2)));
        llSay(0, "old_both_past " + (string)(osOldList2ListStrided([1, 2.5, "x", <4,5,6>, 7.5, "z", 8], 9, 12, 2)));
        llSay(0, "old_neg_index " + (string)(osOldList2ListStrided([1, 2.5, "x", <4,5,6>, 7.5, "z", 8], -2, 4, 2)));
        llSay(0, "old_neg_end " + (string)(osOldList2ListStrided([1, 2.5, "x", <4,5,6>, 7.5, "z", 8], 1, -1, 2)));
    }
}
