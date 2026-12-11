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
        llSay(0, "vecmag_zero " + F(llVecMag(<0.0,0.0,0.0>)));
        llSay(0, "vecmag_345 " + F(llVecMag(<3.0,4.0,0.0>)));
        llSay(0, "vecmag_123 " + F(llVecMag(<1.0,2.0,3.0>)));
        llSay(0, "vecmag_neg " + F(llVecMag(<-1.5,2.25,-3.125>)));
        llSay(0, "vecmag_fraction " + F(llVecMag(<0.1,0.2,0.3>)));
        llSay(0, "vecmag_rounding " + F(llVecMag(<9.12,8.96,-8.87>)));
        llSay(0, "vecmag_underflow " + F(llVecMag(<1.0e-20,0.0,0.0>)));
        llSay(0, "vecmag_overflow " + F(llVecMag(<3.0e38,3.0e38,0.0>)));
        llSay(0, "vecmag_big " + F(llVecMag(<1.0e19,1.0e19,1.0e19>)));
        llSay(0, "vecmag_nan " + F(llVecMag(<llSqrt(-1.0),0.0,0.0>)));
        llSay(0, "vecmag_inf " + F(llVecMag(<llPow(0.0,-1.0),1.0,0.0>)));
        llSay(0, "vecmag_neg_inf " + F(llVecMag(<0.0,0.0 - llPow(0.0,-1.0),0.0>)));
        llSay(0, "vecnorm_zero " + V(llVecNorm(<0.0,0.0,0.0>)));
        llSay(0, "vecnorm_unit " + V(llVecNorm(<1.0,0.0,0.0>)));
        llSay(0, "vecnorm_123 " + V(llVecNorm(<1.0,2.0,3.0>)));
        llSay(0, "vecnorm_neg " + V(llVecNorm(<-3.0,4.0,-12.0>)));
        llSay(0, "vecnorm_fraction " + V(llVecNorm(<0.1,0.2,0.3>)));
        llSay(0, "vecnorm_divide " + V(llVecNorm(<3.03,5.77,-8.12>)));
        llSay(0, "vecnorm_cutoff_below " + V(llVecNorm(<0.0009,0.0,0.0>)));
        llSay(0, "vecnorm_cutoff_at " + V(llVecNorm(<0.001,0.0,0.0>)));
        llSay(0, "vecnorm_cutoff_above " + V(llVecNorm(<0.0011,0.0,0.0>)));
        llSay(0, "vecnorm_small_spread " + V(llVecNorm(<0.0006,0.0006,0.0006>)));
        llSay(0, "vecnorm_nan " + V(llVecNorm(<llSqrt(-1.0),1.0,0.0>)));
        llSay(0, "vecnorm_inf " + V(llVecNorm(<llPow(0.0,-1.0),1.0,0.0>)));
        llSay(0, "vecnorm_overflow " + V(llVecNorm(<3.0e38,3.0e38,0.0>)));
        llSay(0, "vecnorm_neg_zero " + V(llVecNorm(<(-1.0 * llSqrt(0.0)),2.0,0.0>)));
        llSay(0, "vecdist_same " + F(llVecDist(<1.0,2.0,3.0>,<1.0,2.0,3.0>)));
        llSay(0, "vecdist_345 " + F(llVecDist(<0.0,0.0,0.0>,<3.0,4.0,0.0>)));
        llSay(0, "vecdist_123 " + F(llVecDist(<1.0,2.0,3.0>,<4.0,6.0,8.0>)));
        llSay(0, "vecdist_fraction " + F(llVecDist(<0.1,0.2,0.3>,<-0.4,0.5,1.7>)));
        llSay(0, "vecdist_cancel " + F(llVecDist(<16777216.0,0.0,0.0>,<16777215.0,0.0,0.0>)));
        llSay(0, "vecdist_overflow " + F(llVecDist(<2.0e19,0.0,0.0>,<0.0,0.0,0.0>)));
        llSay(0, "vecdist_huge " + F(llVecDist(<3.0e38,0.0,0.0>,<-3.0e38,0.0,0.0>)));
        llSay(0, "vecdist_nan " + F(llVecDist(<llSqrt(-1.0),0.0,0.0>,<0.0,0.0,0.0>)));
        llSay(0, "vecdist_inf " + F(llVecDist(<llPow(0.0,-1.0),0.0,0.0>,<1.0,0.0,0.0>)));
    }
}
