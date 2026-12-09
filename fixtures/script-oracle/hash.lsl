default
{
    state_entry()
    {
        llSay(0, "md5_empty_zero " + (string)(llMD5String("", 0)));
        llSay(0, "md5_abc_zero " + (string)(llMD5String("abc", 0)));
        llSay(0, "md5_abc_negative " + (string)(llMD5String("abc", -5)));
        llSay(0, "md5_abc_large " + (string)(llMD5String("abc", 1234567)));
        llSay(0, "md5_nonascii " + (string)(llMD5String("héllo wérld", 3)));
        llSay(0, "sha256_empty " + (string)(llSHA256String("")));
        llSay(0, "sha256_abc " + (string)(llSHA256String("abc")));
        llSay(0, "sha256_nonce_empty " + (string)(llSHA256String("", 0)));
        llSay(0, "sha256_nonce_abc " + (string)(llSHA256String("abc", 7)));
        llSay(0, "sha1_empty " + (string)(llSHA1String("")));
        llSay(0, "sha1_abc " + (string)(llSHA1String("abc")));
        llSay(0, "os_sha256_abc " + (string)(osSHA256("abc")));
        llSay(0, "iw_sha256_abc " + (string)(iwSHA256String("abc")));
        llSay(0, "compute_md5 " + (string)(llComputeHash("abc", "md5")));
        llSay(0, "compute_sha1 " + (string)(llComputeHash("abc", "sha1")));
        llSay(0, "compute_sha256 " + (string)(llComputeHash("abc", "sha256")));
        llSay(0, "compute_sha384 " + (string)(llComputeHash("abc", "sha384")));
        llSay(0, "compute_sha512 " + (string)(llComputeHash("abc", "sha512")));
        llSay(0, "compute_md5_sha1 " + (string)(llComputeHash("abc", "md5_sha1")));
        llSay(0, "compute_upper_sha256 " + (string)(llComputeHash("abc", "SHA256")));
        llSay(0, "compute_empty_algo " + (string)(llComputeHash("abc", "")));
        llSay(0, "compute_sha224 " + (string)(llComputeHash("abc", "sha224")));
        llSay(0, "compute_misspelled " + (string)(llComputeHash("abc", "shha1")));
        llSay(0, "compute_struck_d " + (string)(llComputeHash("abc", "Mⅅ5")));
        llSay(0, "hmac_md5 " + (string)(llHMAC("abc", "key", "md5")));
        llSay(0, "hmac_sha1 " + (string)(llHMAC("abc", "key", "sha1")));
        llSay(0, "hmac_sha256 " + (string)(llHMAC("abc", "key", "sha256")));
        llSay(0, "hmac_sha384 " + (string)(llHMAC("abc", "key", "sha384")));
        llSay(0, "hmac_sha512 " + (string)(llHMAC("abc", "key", "sha512")));
        llSay(0, "hmac_empty_key " + (string)(llHMAC("abc", "", "sha256")));
        llSay(0, "hmac_empty_msg " + (string)(llHMAC("", "key", "sha256")));
        llSay(0, "hmac_long_key " + (string)(llHMAC("abc", "kkkkkkkkkkkkkkkkkkkkkkkkkkkkkkkkkkkkkkkkkkkkkkkkkkkkkkkkkkkkkkkkkkkkkkkkkkkkkkkkkkkkkkkkkkkkkkkkkkkkkkkkkkkkkkkkkkkkkkkkkkkkkkkkkkkkkkkkkkkkkkkkkkkkkkkkkkkkkkkkkkkkkkkkkkkkkkkkkkkkkkkkkkkkkkkkkkkkkkkk", "sha256")));
        llSay(0, "hmac_sha224 " + (string)(llHMAC("abc", "key", "sha224")));
        llSay(0, "hmac_unknown " + (string)(llHMAC("abc", "key", "rot13")));
        llSay(0, "hmac_long_algo_cut " + (string)(llHMAC("abc", "key", "éééééééééééééééééééééééééééééééééééééééééééééééééééééééééééééééééééééééééééééééééééééééééééééééééééééééééééééééééééééééééééééééééééééééééééééééééééééééééééééééééééééééééééééééééééééééééééééééééééééééééééééééééééééééééééééééééééééééééééééééééééééééééééééééééééééééééééééééééééééééééééééééééééééééééééééééééééééééééééééééééééééééééééééééééééééééééééééééééééééééééééééééééééééééééééééééééééééééééééééééééééééééééééééééééééééééééééééééééééééééééééééééééééééééééééééééééééééééééééééééééééééééééééééééééééé")));
        llSay(0, "hash_empty " + (string)(llHash("")));
        llSay(0, "hash_one_char " + (string)(llHash("a")));
        llSay(0, "hash_abc " + (string)(llHash("abc")));
        llSay(0, "hash_nonascii " + (string)(llHash("héllo")));
        llSay(0, "hash_surrogate " + (string)(llHash("😀")));
        llSay(0, "compute_long_algo_cut " + (string)(llComputeHash("abc", "aaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaa")));
    }
}
