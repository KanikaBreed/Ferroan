default
{
    state_entry()
    {
        llSay(0, "floor_zero " + (string)(llFloor(0.0)));
        llSay(0, "floor_two_half " + (string)(llFloor(2.5)));
        llSay(0, "floor_neg_two_half " + (string)(llFloor(-2.5)));
        llSay(0, "floor_just_under_top " + (string)(llFloor(2147483520.0)));
        llSay(0, "floor_top " + (string)(llFloor(2147483648.0)));
        llSay(0, "floor_bottom " + (string)(llFloor(-2147483648.0)));
        llSay(0, "floor_below_bottom " + (string)(llFloor(-2147483904.0)));
        llSay(0, "floor_neg_2147483649 " + (string)(llFloor(-2147483649.0)));
        llSay(0, "floor_nan " + (string)(llFloor(llSqrt(-1.0))));
        llSay(0, "floor_pos_inf " + (string)(llFloor(llPow(0.0,-1.0))));
        llSay(0, "floor_neg_inf " + (string)(llFloor(0.0 - llPow(0.0,-1.0))));
        llSay(0, "floor_int_max " + (string)(llFloor(2147483647)));
        llSay(0, "floor_int_min " + (string)(llFloor(-2147483648)));
        llSay(0, "ceil_zero " + (string)(llCeil(0.0)));
        llSay(0, "ceil_two_half " + (string)(llCeil(2.5)));
        llSay(0, "ceil_neg_two_half " + (string)(llCeil(-2.5)));
        llSay(0, "ceil_just_under_top " + (string)(llCeil(2147483520.0)));
        llSay(0, "ceil_top " + (string)(llCeil(2147483648.0)));
        llSay(0, "ceil_bottom " + (string)(llCeil(-2147483648.0)));
        llSay(0, "ceil_below_bottom " + (string)(llCeil(-2147483904.0)));
        llSay(0, "ceil_neg_2147483649 " + (string)(llCeil(-2147483649.0)));
        llSay(0, "ceil_nan " + (string)(llCeil(llSqrt(-1.0))));
        llSay(0, "ceil_pos_inf " + (string)(llCeil(llPow(0.0,-1.0))));
        llSay(0, "ceil_neg_inf " + (string)(llCeil(0.0 - llPow(0.0,-1.0))));
        llSay(0, "ceil_int_max " + (string)(llCeil(2147483647)));
        llSay(0, "ceil_int_min " + (string)(llCeil(-2147483648)));
        llSay(0, "round_zero " + (string)(llRound(0.0)));
        llSay(0, "round_two_half " + (string)(llRound(2.5)));
        llSay(0, "round_neg_two_half " + (string)(llRound(-2.5)));
        llSay(0, "round_half " + (string)(llRound(0.5)));
        llSay(0, "round_neg_half " + (string)(llRound(-0.5)));
        llSay(0, "round_three_half " + (string)(llRound(3.5)));
        llSay(0, "round_two_four " + (string)(llRound(2.4)));
        llSay(0, "round_two_six " + (string)(llRound(2.6)));
        llSay(0, "round_neg_two_four " + (string)(llRound(-2.4)));
        llSay(0, "round_just_under_top " + (string)(llRound(2147483520.0)));
        llSay(0, "round_top " + (string)(llRound(2147483648.0)));
        llSay(0, "round_bottom " + (string)(llRound(-2147483648.0)));
        llSay(0, "round_below_bottom " + (string)(llRound(-2147483904.0)));
        llSay(0, "round_neg_2147483649 " + (string)(llRound(-2147483649.0)));
        llSay(0, "round_nan " + (string)(llRound(llSqrt(-1.0))));
        llSay(0, "round_pos_inf " + (string)(llRound(llPow(0.0,-1.0))));
        llSay(0, "round_neg_inf " + (string)(llRound(0.0 - llPow(0.0,-1.0))));
        llSay(0, "round_int_max " + (string)(llRound(2147483647)));
        llSay(0, "modpow_normal " + (string)(llModPow(2,10,1000)));
        llSay(0, "modpow_exp_zero " + (string)(llModPow(5,0,7)));
        llSay(0, "modpow_exp_neg " + (string)(llModPow(5,-1,7)));
        llSay(0, "modpow_neg_base " + (string)(llModPow(-3,1,5)));
        llSay(0, "modpow_neg_base_pow " + (string)(llModPow(-3,3,5)));
        llSay(0, "modpow_base_ge_mod " + (string)(llModPow(7,1,5)));
        llSay(0, "modpow_mod_one " + (string)(llModPow(123,456,1)));
        llSay(0, "modpow_wide_mod " + (string)(llModPow(2147483646,2,2147483647)));
        llSay(0, "modpow_big_exp " + (string)(llModPow(2,31,1000000007)));
    }
}
