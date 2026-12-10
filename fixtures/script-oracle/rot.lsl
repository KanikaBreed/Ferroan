string F(float f)
{
    if (f != f) return "nan";
    string s = "+";
    if (f < 0.0)
    {
        s = "-";
        f = -f;
    }
    else if (f == 0.0)
    {
        if (llAtan2(0.0, f) > 1.0) s = "-";
        return s + "0";
    }
    if (f - f != 0.0) return s + "inf";
    integer e = 0;
    while (f >= 2.0)
    {
        f = f / 2.0;
        e = e + 1;
    }
    while (f < 1.0)
    {
        f = f * 2.0;
        e = e - 1;
    }
    return s + (string)((integer)(f * 8388608.0)) + "p" + (string)(e - 23);
}

string V(vector v)
{
    return "<" + F(v.x) + "," + F(v.y) + "," + F(v.z) + ">";
}

default
{
    state_entry()
    {
        llSay(0, "rot2axis_identity " + V(llRot2Axis(<0.0,0.0,0.0,1.0>)));
        llSay(0, "rot2axis_zero " + V(llRot2Axis(<0.0,0.0,0.0,0.0>)));
        llSay(0, "rot2axis_x90 " + V(llRot2Axis(<0.70710678,0.0,0.0,0.70710678>)));
        llSay(0, "rot2axis_neg_w " + V(llRot2Axis(<0.6,0.0,0.0,-0.8>)));
        llSay(0, "rot2axis_tiny " + V(llRot2Axis(<0.005,0.0,0.0,0.9999875>)));
        llSay(0, "rot2axis_unnormalized " + V(llRot2Axis(<1.0,2.0,3.0,4.0>)));
        llSay(0, "rot2axis_mixed " + V(llRot2Axis(<0.1,-0.2,0.3,-0.9>)));
        llSay(0, "rot2axis_below_cutoff " + V(llRot2Axis(<1.0e-13,0.0,0.0,1.0>)));
        llSay(0, "rot2axis_above_cutoff " + V(llRot2Axis(<2.0e-12,0.0,0.0,1.0>)));
        llSay(0, "rot2axis_neg_zero_w " + V(llRot2Axis(<0.6,0.0,0.0,(-1.0 * llSqrt(0.0))>)));
        llSay(0, "rot2axis_nan " + V(llRot2Axis(<llSqrt(-1.0),0.0,0.0,1.0>)));
        llSay(0, "rot2axis_inf " + V(llRot2Axis(<llPow(0.0,-1.0),0.0,0.0,1.0>)));
        llSay(0, "rot2axis_double_squares " + V(llRot2Axis(<0.2475,0.5494,0.2737,0.441>)));
        llSay(0, "rot2angle_identity " + F(llRot2Angle(<0.0,0.0,0.0,1.0>)));
        llSay(0, "rot2angle_zero " + F(llRot2Angle(<0.0,0.0,0.0,0.0>)));
        llSay(0, "rot2angle_x90 " + F(llRot2Angle(<0.70710678,0.0,0.0,0.70710678>)));
        llSay(0, "rot2angle_neg_w " + F(llRot2Angle(<0.6,0.0,0.0,-0.8>)));
        llSay(0, "rot2angle_tiny " + F(llRot2Angle(<0.005,0.0,0.0,0.9999875>)));
        llSay(0, "rot2angle_unnormalized " + F(llRot2Angle(<1.0,2.0,3.0,4.0>)));
        llSay(0, "rot2angle_mixed " + F(llRot2Angle(<0.1,-0.2,0.3,-0.9>)));
        llSay(0, "rot2angle_half_turn " + F(llRot2Angle(<1.0,0.0,0.0,0.0>)));
        llSay(0, "rot2angle_large " + F(llRot2Angle(<1000.0,0.0,0.0,1000.0>)));
        llSay(0, "rot2angle_nan " + F(llRot2Angle(<llSqrt(-1.0),0.0,0.0,1.0>)));
        llSay(0, "rot2angle_inf " + F(llRot2Angle(<llPow(0.0,-1.0),0.0,0.0,1.0>)));
        llSay(0, "rot2angle_double_squares " + F(llRot2Angle(<0.2475,0.5494,0.2737,0.441>)));
        llSay(0, "angle_same " + F(llAngleBetween(<0.0,0.0,0.0,1.0>,<0.0,0.0,0.0,1.0>)));
        llSay(0, "angle_zero_both " + F(llAngleBetween(<0.0,0.0,0.0,0.0>,<0.0,0.0,0.0,0.0>)));
        llSay(0, "angle_zero_one " + F(llAngleBetween(<0.0,0.0,0.0,0.0>,<0.70710678,0.0,0.0,0.70710678>)));
        llSay(0, "angle_x90 " + F(llAngleBetween(<0.0,0.0,0.0,1.0>,<0.70710678,0.0,0.0,0.70710678>)));
        llSay(0, "angle_opposite_sign " + F(llAngleBetween(<0.0,0.0,0.0,1.0>,<0.0,0.0,0.0,-1.0>)));
        llSay(0, "angle_half_turn " + F(llAngleBetween(<0.0,0.0,0.0,1.0>,<1.0,0.0,0.0,0.0>)));
        llSay(0, "angle_tiny " + F(llAngleBetween(<0.0,0.0,0.0,1.0>,<0.005,0.0,0.0,0.9999875>)));
        llSay(0, "angle_neg_w " + F(llAngleBetween(<0.70710678,0.0,0.0,0.70710678>,<0.6,0.0,0.0,-0.8>)));
        llSay(0, "angle_unnormalized " + F(llAngleBetween(<1.0,2.0,3.0,4.0>,<4.0,3.0,2.0,1.0>)));
        llSay(0, "angle_quotient_one " + F(llAngleBetween(<0.1,0.2,0.3,0.927>,<0.2,0.4,0.6,1.854>)));
        llSay(0, "angle_near_parallel " + F(llAngleBetween(<0.1,0.2,0.3,0.4>,<0.3,0.6,0.9,1.2>)));
        llSay(0, "angle_quotient_above_one " + F(llAngleBetween(<0.78,0.24,-0.14,-0.07>,<1.482,0.456,-0.266,-0.133>)));
        llSay(0, "angle_nan " + F(llAngleBetween(<llSqrt(-1.0),0.0,0.0,1.0>,<0.0,0.0,0.0,1.0>)));
        llSay(0, "angle_inf " + F(llAngleBetween(<llPow(0.0,-1.0),0.0,0.0,1.0>,<0.0,0.0,0.0,1.0>)));
        llSay(0, "angle_inf_zero " + F(llAngleBetween(<llPow(0.0,-1.0),0.0,0.0,1.0>,<0.0,0.0,0.0,0.0>)));
        llSay(0, "angle_zero_inf " + F(llAngleBetween(<0.0,0.0,0.0,0.0>,<llPow(0.0,-1.0),0.0,0.0,1.0>)));
    }
}
