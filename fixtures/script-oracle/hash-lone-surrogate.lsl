default
{
    state_entry()
    {
        llSay(0, "compute_pair_ctrl " + (string)(llComputeHash(llGetSubString("😀", 0, 1), "md5")));
        llSay(0, "hash_pair_ctrl " + (string)(llHash(llGetSubString("😀", 0, 1))));
        llSay(0, "md5_lone_high " + (string)(llMD5String(llGetSubString("😀", 0, 0), 7)));
        llSay(0, "sha1_lone_high " + (string)(llSHA1String(llGetSubString("😀", 0, 0))));
        llSay(0, "sha256_lone_high " + (string)(llSHA256String(llGetSubString("😀", 0, 0))));
        llSay(0, "iw_sha256_lone_high " + (string)(iwSHA256String(llGetSubString("😀", 0, 0))));
        llSay(0, "compute_md5_lone_high " + (string)(llComputeHash(llGetSubString("😀", 0, 0), "md5")));
        llSay(0, "compute_md5_sha1_lone_high " + (string)(llComputeHash(llGetSubString("😀", 0, 0), "md5_sha1")));
        llSay(0, "hmac_lone_msg " + (string)(llHMAC(llGetSubString("😀", 0, 0), "key", "sha256")));
        llSay(0, "hmac_lone_key " + (string)(llHMAC("abc", llGetSubString("😀", 0, 0), "sha256")));
        llSay(0, "hash_lone_high " + (string)(llHash(llGetSubString("😀", 0, 0))));
        llSay(0, "compute_md5_lone_low " + (string)(llComputeHash(llGetSubString("😀", 1, 1), "md5")));
        llSay(0, "hash_lone_low " + (string)(llHash(llGetSubString("😀", 1, 1))));
        llSay(0, "md5_lone_mixed " + (string)(llMD5String("a" + llGetSubString("😀", 0, 0) + "b", 0)));
        llSay(0, "sha256_lone_mixed " + (string)(llSHA256String(llGetSubString("😀", 0, 0) + "z")));
        llSay(0, "compute_lone_algo " + (string)(llComputeHash("abc", llGetSubString("😀", 0, 0))));
        llSay(0, "hmac_lone_algo " + (string)(llHMAC("abc", "key", llGetSubString("😀", 0, 0))));
    }
}
