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
        llSay(0, "ground_center " + F(llGround(<0.0,0.0,0.0>)));
        llSay(0, "ground_dy_gt_dx " + F(llGround(<0.0,0.8,0.0>)));
        llSay(0, "ground_dx_gt_dy " + F(llGround(<0.6,-0.4,0.0>)));
        llSay(0, "ground_negative_offset " + F(llGround(<-0.625,0.375,0.0>)));
        llSay(0, "ground_west_edge " + F(llGround(<-200.0,0.0,0.0>)));
        llSay(0, "ground_east_edge " + F(llGround(<200.0,0.0,0.0>)));
        llSay(0, "ground_south_edge " + F(llGround(<0.0,-200.0,0.0>)));
        llSay(0, "ground_north_edge " + F(llGround(<0.0,200.0,0.0>)));
        llSay(0, "ground_corner_sw " + F(llGround(<-150.0,-150.0,0.0>)));
        llSay(0, "ground_corner_ne " + F(llGround(<200.0,200.0,0.0>)));
        llSay(0, "slope_center_nw " + V(llGroundSlope(<0.0,0.0,0.0>)));
        llSay(0, "slope_diagonal_boundary " + V(llGroundSlope(<0.5,0.0,0.0>)));
        llSay(0, "slope_se " + V(llGroundSlope(<0.6,0.0,0.0>)));
        llSay(0, "slope_west_edge " + V(llGroundSlope(<-200.0,0.0,0.0>)));
        llSay(0, "slope_east_edge " + V(llGroundSlope(<200.0,0.0,0.0>)));
        llSay(0, "slope_south_edge " + V(llGroundSlope(<0.0,-200.0,0.0>)));
        llSay(0, "slope_north_edge " + V(llGroundSlope(<0.0,200.0,0.0>)));
        llSay(0, "normal_center " + V(llGroundNormal(<0.0,0.0,0.0>)));
        llSay(0, "normal_east_edge " + V(llGroundNormal(<200.0,0.0,0.0>)));
        llSay(0, "contour_center " + V(llGroundContour(<0.0,0.0,0.0>)));
        llSay(0, "contour_east_edge " + V(llGroundContour(<200.0,0.0,0.0>)));
        llSay(0, "water_center " + F(llWater(<0.0,0.0,0.0>)));
        llSay(0, "water_far_offset " + F(llWater(<123.5,-45.25,0.0>)));
        llSay(0, "water_off_region " + F(llWater(<-500.0,500.0,0.0>)));
    }
}
