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
        string privKey = "-----BEGIN PRIVATE KEY-----\n" + "MIIEvgIBADANBgkqhkiG9w0BAQEFAASCBKgwggSkAgEAAoIBAQCp1jG1HPmVXL5y\n" + "oqN6ldGy3UATZq9SOsm9xvVZ08mb0X9TYkubdcOxFcnhbrdAZ/XbWFch2x5dR+2x\n" + "RaViPToPtkivA4+YT7MrjQiXc8oS/ql6Rgv5VWEQ3gHQVrfOjBbguCydYXEY1f9D\n" + "ASzG4D4wZpGjJYzYGqcbSAQ0xv0DRIZGxknKvY34I1lrsJu+smusASpL3hRQkdMV\n" + "Af+UMdNZfblv6S5BkCrl2fzExnVUahZjfVXr/kdGXLRfAjnyROPfNQhsLVgh7wmw\n" + "uvP1B9zXM1eThefi8tacx/ZBIIc4Sh3ixVWNQxZy56CJxZjVJLQZ8wEs8okYojEv\n" + "E5+NMgwzAgMBAAECggEABe5sTGSRD6pUuTD85jcW3IxL98fj4sp/nGUdnhMYPQNG\n" + "bLJHubIvMQWo+0dTY9ukA0Xei4wl6O2uKD0qcKsUVmzwG0ygiZoFXXjOqAHSbAwz\n" + "/W7QB3ErGdyAnuoOzH12ZXq8WoxT16FoCZfTT7Up9theL1IMZslN5+7OVsy5FJGt\n" + "Y+l0N8XUDrESgNfSGU1otvQO5DUZ0LAUIO6de7xxnIdZsdshXtHBkOU6FJT3x81t\n" + "+YMFk6wQxNNpUx5LpjJ9p1LZGmmYLPezDy+kaOQwAgIef/r3whZ/5hYsD5G9F9O1\n" + "8Dl4I5i3pYTa/1aIS3r03OJI/CrQ0uJnpBF5BUDygQKBgQDuFQWSuwobfPtUC74U\n" + "xiHrpn+fDqb2tVPyE4KXhebxS68DeWWvroGfyM7QvdgjFaz2WexzqrBFb+f7rvoK\n" + "SE9mlWQ3ZEKaFpjxIRbdgDC973X5PtlBLgJDG+nYxVJFethvFWCVLWHpsQTj1q/T\n" + "wZvTZlkuJ72NRoERd9RdM/yawwKBgQC2nlSy/K50kgawyBwTDysS0PwaYErA+W4y\n" + "I9G5wXuWg6IrfkAz/8hCVra6i0mjlcGUTL4sOLXA9IAz4s8llk120mTyRAOBzoEh\n" + "5vBehFfH3WQC6qgHDBvAWzvUAWA2eC/OwO7G91yP1EMjT4CmKOoabvnlFttN3K9K\n" + "1iv9JQBR0QKBgQCZzDqtbuY4m6Q/xtYj1VpUQFpxBaYV+U0hNDlIaNenSJzmQaXO\n" + "t4xFDBOOBRV6lKYG/lAg6EK2mHPjwkUEH3IrcpYqsjnUEIT8P8Plksnp6KbtPAxc\n" + "brxHXeDSh6V9/L2UBNs/gvGdZR0jkaxDvu5KwfMaPdHVUZZPEnm9O7gSwQKBgGHF\n" + "w3NQ9dZTmGFtwhoyNM2ONmuowl0vLmCJ7O+XN6QONfUzUwyEFaPu6UZW7MY4l7ve\n" + "mrLyad01Cq688EsffbnwSzuqTnZhKaINEwSHtre7QKCPIgcj5HfIYO/RDMIc9vur\n" + "MCw2o8gdzRRKrIZJwY0FfaW55xB45yEaKdMOzG0BAoGBAL3wQprIlD0aQixiwWN1\n" + "SjvaxdiM7tOKluULsYlr3gJeb3lUnAmMM+x/orieprwYhv3X7/sVV8JCrXcmyD3w\n" + "g2MeVFqxf5Q20TESUbrMqh820lnZry4v9IF1U72WqfGIJBtAqqrm0LAq2tS4f9rJ\n" + "0k4Hd7s6tBCdYJfj/UnYTe0w\n" + "-----END PRIVATE KEY-----\n"
            ;
        string pubKey = "-----BEGIN PUBLIC KEY-----\n" + "MIIBIjANBgkqhkiG9w0BAQEFAAOCAQ8AMIIBCgKCAQEAqdYxtRz5lVy+cqKjepXR\n" + "st1AE2avUjrJvcb1WdPJm9F/U2JLm3XDsRXJ4W63QGf121hXIdseXUftsUWlYj06\n" + "D7ZIrwOPmE+zK40Il3PKEv6pekYL+VVhEN4B0Fa3zowW4LgsnWFxGNX/QwEsxuA+\n" + "MGaRoyWM2BqnG0gENMb9A0SGRsZJyr2N+CNZa7CbvrJrrAEqS94UUJHTFQH/lDHT\n" + "WX25b+kuQZAq5dn8xMZ1VGoWY31V6/5HRly0XwI58kTj3zUIbC1YIe8JsLrz9Qfc\n" + "1zNXk4Xn4vLWnMf2QSCHOEod4sVVjUMWcuegicWY1SS0GfMBLPKJGKIxLxOfjTIM\n" + "MwIDAQAB\n" + "-----END PUBLIC KEY-----\n";
        string mismatchedPem = "-----BEGIN PRIVATE KEY-----\n" + "MIIBIjANBgkqhkiG9w0BAQEFAAOCAQ8AMIIBCgKCAQEAqdYxtRz5lVy+cqKjepXR\n" + "st1AE2avUjrJvcb1WdPJm9F/U2JLm3XDsRXJ4W63QGf121hXIdseXUftsUWlYj06\n" + "D7ZIrwOPmE+zK40Il3PKEv6pekYL+VVhEN4B0Fa3zowW4LgsnWFxGNX/QwEsxuA+\n" + "MGaRoyWM2BqnG0gENMb9A0SGRsZJyr2N+CNZa7CbvrJrrAEqS94UUJHTFQH/lDHT\n" + "WX25b+kuQZAq5dn8xMZ1VGoWY31V6/5HRly0XwI58kTj3zUIbC1YIe8JsLrz9Qfc\n" + "1zNXk4Xn4vLWnMf2QSCHOEod4sVVjUMWcuegicWY1SS0GfMBLPKJGKIxLxOfjTIM\n" + "MwIDAQAB\n" + "-----END PRIVATE KEY-----\n";
        string privKeyOneLine = "-----BEGIN PRIVATE KEY-----\n" + "MIIEvgIBADANBgkqhkiG9w0BAQEFAASCBKgwggSkAgEAAoIBAQCp1jG1HPmVXL5yoqN6ldGy3UATZq9SOsm9xvVZ08mb0X9TYkubdcOxFcnhbrdAZ/XbWFch2x5dR+2xRaViPToPtkivA4+YT7MrjQiXc8oS/ql6Rgv5VWEQ3gHQVrfOjBbguCydYXEY1f9DASzG4D4wZpGjJYzYGqcbSAQ0xv0DRIZGxknKvY34I1lrsJu+smusASpL3hRQkdMVAf+UMdNZfblv6S5BkCrl2fzExnVUahZjfVXr/kdGXLRfAjnyROPfNQhsLVgh7wmwuvP1B9zXM1eThefi8tacx/ZBIIc4Sh3ixVWNQxZy56CJxZjVJLQZ8wEs8okYojEvE5+NMgwzAgMBAAECggEABe5sTGSRD6pUuTD85jcW3IxL98fj4sp/nGUdnhMYPQNGbLJHubIvMQWo+0dTY9ukA0Xei4wl6O2uKD0qcKsUVmzwG0ygiZoFXXjOqAHSbAwz" + "/W7QB3ErGdyAnuoOzH12ZXq8WoxT16FoCZfTT7Up9theL1IMZslN5+7OVsy5FJGtY+l0N8XUDrESgNfSGU1otvQO5DUZ0LAUIO6de7xxnIdZsdshXtHBkOU6FJT3x81t+YMFk6wQxNNpUx5LpjJ9p1LZGmmYLPezDy+kaOQwAgIef/r3whZ/5hYsD5G9F9O18Dl4I5i3pYTa/1aIS3r03OJI/CrQ0uJnpBF5BUDygQKBgQDuFQWSuwobfPtUC74UxiHrpn+fDqb2tVPyE4KXhebxS68DeWWvroGfyM7QvdgjFaz2WexzqrBFb+f7rvoKSE9mlWQ3ZEKaFpjxIRbdgDC973X5PtlBLgJDG+nYxVJFethvFWCVLWHpsQTj1q/TwZvTZlkuJ72NRoERd9RdM/yawwKBgQC2nlSy/K50kgawyBwTDysS0PwaYErA+W4yI9G5wXuWg6IrfkAz/8hCVra6i0mjlcGUTL4sOLXA9IAz4s8llk120mTyRAOBzoEh" + "5vBehFfH3WQC6qgHDBvAWzvUAWA2eC/OwO7G91yP1EMjT4CmKOoabvnlFttN3K9K1iv9JQBR0QKBgQCZzDqtbuY4m6Q/xtYj1VpUQFpxBaYV+U0hNDlIaNenSJzmQaXOt4xFDBOOBRV6lKYG/lAg6EK2mHPjwkUEH3IrcpYqsjnUEIT8P8Plksnp6KbtPAxcbrxHXeDSh6V9/L2UBNs/gvGdZR0jkaxDvu5KwfMaPdHVUZZPEnm9O7gSwQKBgGHFw3NQ9dZTmGFtwhoyNM2ONmuowl0vLmCJ7O+XN6QONfUzUwyEFaPu6UZW7MY4l7vemrLyad01Cq688EsffbnwSzuqTnZhKaINEwSHtre7QKCPIgcj5HfIYO/RDMIc9vurMCw2o8gdzRRKrIZJwY0FfaW55xB45yEaKdMOzG0BAoGBAL3wQprIlD0aQixiwWN1SjvaxdiM7tOKluULsYlr3gJeb3lUnAmMM+x/orieprwYhv3X7/sVV8JCrXcmyD3w" + "g2MeVFqxf5Q20TESUbrMqh820lnZry4v9IF1U72WqfGIJBtAqqrm0LAq2tS4f9rJ0k4Hd7s6tBCdYJfj/UnYTe0w\n" + "-----END PRIVATE KEY-----\n";
        string privKeyWidth76 = "-----BEGIN PRIVATE KEY-----\n" + "MIIEvgIBADANBgkqhkiG9w0BAQEFAASCBKgwggSkAgEAAoIBAQCp1jG1HPmVXL5yoqN6ldGy3UAT\n" + "Zq9SOsm9xvVZ08mb0X9TYkubdcOxFcnhbrdAZ/XbWFch2x5dR+2xRaViPToPtkivA4+YT7MrjQiX\n" + "c8oS/ql6Rgv5VWEQ3gHQVrfOjBbguCydYXEY1f9DASzG4D4wZpGjJYzYGqcbSAQ0xv0DRIZGxknK\n" + "vY34I1lrsJu+smusASpL3hRQkdMVAf+UMdNZfblv6S5BkCrl2fzExnVUahZjfVXr/kdGXLRfAjny\n" + "ROPfNQhsLVgh7wmwuvP1B9zXM1eThefi8tacx/ZBIIc4Sh3ixVWNQxZy56CJxZjVJLQZ8wEs8okY\n" + "ojEvE5+NMgwzAgMBAAECggEABe5sTGSRD6pUuTD85jcW3IxL98fj4sp/nGUdnhMYPQNGbLJHubIv\n" + "MQWo+0dTY9ukA0Xei4wl6O2uKD0qcKsUVmzwG0ygiZoFXXjOqAHSbAwz/W7QB3ErGdyAnuoOzH12\n" + "ZXq8WoxT16FoCZfTT7Up9theL1IMZslN5+7OVsy5FJGtY+l0N8XUDrESgNfSGU1otvQO5DUZ0LAU\n" + "IO6de7xxnIdZsdshXtHBkOU6FJT3x81t+YMFk6wQxNNpUx5LpjJ9p1LZGmmYLPezDy+kaOQwAgIe\n" + "f/r3whZ/5hYsD5G9F9O18Dl4I5i3pYTa/1aIS3r03OJI/CrQ0uJnpBF5BUDygQKBgQDuFQWSuwob\n" + "fPtUC74UxiHrpn+fDqb2tVPyE4KXhebxS68DeWWvroGfyM7QvdgjFaz2WexzqrBFb+f7rvoKSE9m\n" + "lWQ3ZEKaFpjxIRbdgDC973X5PtlBLgJDG+nYxVJFethvFWCVLWHpsQTj1q/TwZvTZlkuJ72NRoER\n" + "d9RdM/yawwKBgQC2nlSy/K50kgawyBwTDysS0PwaYErA+W4yI9G5wXuWg6IrfkAz/8hCVra6i0mj\n" + "lcGUTL4sOLXA9IAz4s8llk120mTyRAOBzoEh5vBehFfH3WQC6qgHDBvAWzvUAWA2eC/OwO7G91yP\n" + "1EMjT4CmKOoabvnlFttN3K9K1iv9JQBR0QKBgQCZzDqtbuY4m6Q/xtYj1VpUQFpxBaYV+U0hNDlI\n" + "aNenSJzmQaXOt4xFDBOOBRV6lKYG/lAg6EK2mHPjwkUEH3IrcpYqsjnUEIT8P8Plksnp6KbtPAxc\n" + "brxHXeDSh6V9/L2UBNs/gvGdZR0jkaxDvu5KwfMaPdHVUZZPEnm9O7gSwQKBgGHFw3NQ9dZTmGFt\n" + "whoyNM2ONmuowl0vLmCJ7O+XN6QONfUzUwyEFaPu6UZW7MY4l7vemrLyad01Cq688EsffbnwSzuq\n" + "TnZhKaINEwSHtre7QKCPIgcj5HfIYO/RDMIc9vurMCw2o8gdzRRKrIZJwY0FfaW55xB45yEaKdMO\n" + "zG0BAoGBAL3wQprIlD0aQixiwWN1SjvaxdiM7tOKluULsYlr3gJeb3lUnAmMM+x/orieprwYhv3X\n" + "7/sVV8JCrXcmyD3wg2MeVFqxf5Q20TESUbrMqh820lnZry4v9IF1U72WqfGIJBtAqqrm0LAq2tS4\n" + "f9rJ0k4Hd7s6tBCdYJfj/UnYTe0w\n" + "-----END PRIVATE KEY-----\n";
        string privKeyIndented = "-----BEGIN PRIVATE KEY-----\n" + "  MIIEvgIBADANBgkqhkiG9w0BAQEFAASCBKgwggSkAgEAAoIBAQCp1jG1HPmVXL5y\n" + "  oqN6ldGy3UATZq9SOsm9xvVZ08mb0X9TYkubdcOxFcnhbrdAZ/XbWFch2x5dR+2x\n" + "  RaViPToPtkivA4+YT7MrjQiXc8oS/ql6Rgv5VWEQ3gHQVrfOjBbguCydYXEY1f9D\n" + "  ASzG4D4wZpGjJYzYGqcbSAQ0xv0DRIZGxknKvY34I1lrsJu+smusASpL3hRQkdMV\n" + "  Af+UMdNZfblv6S5BkCrl2fzExnVUahZjfVXr/kdGXLRfAjnyROPfNQhsLVgh7wmw\n" + "  uvP1B9zXM1eThefi8tacx/ZBIIc4Sh3ixVWNQxZy56CJxZjVJLQZ8wEs8okYojEv\n" + "  E5+NMgwzAgMBAAECggEABe5sTGSRD6pUuTD85jcW3IxL98fj4sp/nGUdnhMYPQNG\n" + "  bLJHubIvMQWo+0dTY9ukA0Xei4wl6O2uKD0qcKsUVmzwG0ygiZoFXXjOqAHSbAwz\n" + "  /W7QB3ErGdyAnuoOzH12ZXq8WoxT16FoCZfTT7Up9theL1IMZslN5+7OVsy5FJGt\n" + "  Y+l0N8XUDrESgNfSGU1otvQO5DUZ0LAUIO6de7xxnIdZsdshXtHBkOU6FJT3x81t\n" + "  +YMFk6wQxNNpUx5LpjJ9p1LZGmmYLPezDy+kaOQwAgIef/r3whZ/5hYsD5G9F9O1\n" + "  8Dl4I5i3pYTa/1aIS3r03OJI/CrQ0uJnpBF5BUDygQKBgQDuFQWSuwobfPtUC74U\n" + "  xiHrpn+fDqb2tVPyE4KXhebxS68DeWWvroGfyM7QvdgjFaz2WexzqrBFb+f7rvoK\n" + "  SE9mlWQ3ZEKaFpjxIRbdgDC973X5PtlBLgJDG+nYxVJFethvFWCVLWHpsQTj1q/T\n" + "  wZvTZlkuJ72NRoERd9RdM/yawwKBgQC2nlSy/K50kgawyBwTDysS0PwaYErA+W4y\n" + "  I9G5wXuWg6IrfkAz/8hCVra6i0mjlcGUTL4sOLXA9IAz4s8llk120mTyRAOBzoEh\n" + "  5vBehFfH3WQC6qgHDBvAWzvUAWA2eC/OwO7G91yP1EMjT4CmKOoabvnlFttN3K9K\n" + "  1iv9JQBR0QKBgQCZzDqtbuY4m6Q/xtYj1VpUQFpxBaYV+U0hNDlIaNenSJzmQaXO\n" + "  t4xFDBOOBRV6lKYG/lAg6EK2mHPjwkUEH3IrcpYqsjnUEIT8P8Plksnp6KbtPAxc\n" + "  brxHXeDSh6V9/L2UBNs/gvGdZR0jkaxDvu5KwfMaPdHVUZZPEnm9O7gSwQKBgGHF\n" + "  w3NQ9dZTmGFtwhoyNM2ONmuowl0vLmCJ7O+XN6QONfUzUwyEFaPu6UZW7MY4l7ve\n" + "  mrLyad01Cq688EsffbnwSzuqTnZhKaINEwSHtre7QKCPIgcj5HfIYO/RDMIc9vur\n" + "  MCw2o8gdzRRKrIZJwY0FfaW55xB45yEaKdMOzG0BAoGBAL3wQprIlD0aQixiwWN1\n" + "  SjvaxdiM7tOKluULsYlr3gJeb3lUnAmMM+x/orieprwYhv3X7/sVV8JCrXcmyD3w\n" + "  g2MeVFqxf5Q20TESUbrMqh820lnZry4v9IF1U72WqfGIJBtAqqrm0LAq2tS4f9rJ\n" + "  0k4Hd7s6tBCdYJfj/UnYTe0w\n" + "-----END PRIVATE KEY-----\n";
        string pubKeyOneLine = "-----BEGIN PUBLIC KEY-----\n" + "MIIBIjANBgkqhkiG9w0BAQEFAAOCAQ8AMIIBCgKCAQEAqdYxtRz5lVy+cqKjepXRst1AE2avUjrJvcb1WdPJm9F/U2JLm3XDsRXJ4W63QGf121hXIdseXUftsUWlYj06D7ZIrwOPmE+zK40Il3PKEv6pekYL+VVhEN4B0Fa3zowW4LgsnWFxGNX/QwEsxuA+MGaRoyWM2BqnG0gENMb9A0SGRsZJyr2N+CNZa7CbvrJrrAEqS94UUJHTFQH/lDHTWX25b+kuQZAq5dn8xMZ1VGoWY31V6/5HRly0XwI58kTj3zUIbC1YIe8JsLrz9Qfc1zNXk4Xn4vLWnMf2QSCHOEod4sVVjUMWcuegicWY1SS0GfMBLPKJGKIxLxOfjTIMMwIDAQAB\n" + "-----END PUBLIC KEY-----\n";
        string pubKeyWidth76 = "-----BEGIN PUBLIC KEY-----\n" + "MIIBIjANBgkqhkiG9w0BAQEFAAOCAQ8AMIIBCgKCAQEAqdYxtRz5lVy+cqKjepXRst1AE2avUjrJ\n" + "vcb1WdPJm9F/U2JLm3XDsRXJ4W63QGf121hXIdseXUftsUWlYj06D7ZIrwOPmE+zK40Il3PKEv6p\n" + "ekYL+VVhEN4B0Fa3zowW4LgsnWFxGNX/QwEsxuA+MGaRoyWM2BqnG0gENMb9A0SGRsZJyr2N+CNZ\n" + "a7CbvrJrrAEqS94UUJHTFQH/lDHTWX25b+kuQZAq5dn8xMZ1VGoWY31V6/5HRly0XwI58kTj3zUI\n" + "bC1YIe8JsLrz9Qfc1zNXk4Xn4vLWnMf2QSCHOEod4sVVjUMWcuegicWY1SS0GfMBLPKJGKIxLxOf\n" + "jTIMMwIDAQAB\n" + "-----END PUBLIC KEY-----\n";
        string pubKeyIndented = "-----BEGIN PUBLIC KEY-----\n" + "  MIIBIjANBgkqhkiG9w0BAQEFAAOCAQ8AMIIBCgKCAQEAqdYxtRz5lVy+cqKjepXR\n" + "  st1AE2avUjrJvcb1WdPJm9F/U2JLm3XDsRXJ4W63QGf121hXIdseXUftsUWlYj06\n" + "  D7ZIrwOPmE+zK40Il3PKEv6pekYL+VVhEN4B0Fa3zowW4LgsnWFxGNX/QwEsxuA+\n" + "  MGaRoyWM2BqnG0gENMb9A0SGRsZJyr2N+CNZa7CbvrJrrAEqS94UUJHTFQH/lDHT\n" + "  WX25b+kuQZAq5dn8xMZ1VGoWY31V6/5HRly0XwI58kTj3zUIbC1YIe8JsLrz9Qfc\n" + "  1zNXk4Xn4vLWnMf2QSCHOEod4sVVjUMWcuegicWY1SS0GfMBLPKJGKIxLxOfjTIM\n" + "  MwIDAQAB\n" + "-----END PUBLIC KEY-----\n";
        string privKeyPkcs1 = "-----BEGIN RSA PRIVATE KEY-----\n" + "MIIEpAIBAAKCAQEAqdYxtRz5lVy+cqKjepXRst1AE2avUjrJvcb1WdPJm9F/U2JL\n" + "m3XDsRXJ4W63QGf121hXIdseXUftsUWlYj06D7ZIrwOPmE+zK40Il3PKEv6pekYL\n" + "+VVhEN4B0Fa3zowW4LgsnWFxGNX/QwEsxuA+MGaRoyWM2BqnG0gENMb9A0SGRsZJ\n" + "yr2N+CNZa7CbvrJrrAEqS94UUJHTFQH/lDHTWX25b+kuQZAq5dn8xMZ1VGoWY31V\n" + "6/5HRly0XwI58kTj3zUIbC1YIe8JsLrz9Qfc1zNXk4Xn4vLWnMf2QSCHOEod4sVV\n" + "jUMWcuegicWY1SS0GfMBLPKJGKIxLxOfjTIMMwIDAQABAoIBAAXubExkkQ+qVLkw\n" + "/OY3FtyMS/fH4+LKf5xlHZ4TGD0DRmyyR7myLzEFqPtHU2PbpANF3ouMJejtrig9\n" + "KnCrFFZs8BtMoImaBV14zqgB0mwMM/1u0AdxKxncgJ7qDsx9dmV6vFqMU9ehaAmX\n" + "00+1KfbYXi9SDGbJTefuzlbMuRSRrWPpdDfF1A6xEoDX0hlNaLb0DuQ1GdCwFCDu\n" + "nXu8cZyHWbHbIV7RwZDlOhSU98fNbfmDBZOsEMTTaVMeS6YyfadS2RppmCz3sw8v\n" + "pGjkMAICHn/698IWf+YWLA+RvRfTtfA5eCOYt6WE2v9WiEt69NziSPwq0NLiZ6QR\n" + "eQVA8oECgYEA7hUFkrsKG3z7VAu+FMYh66Z/nw6m9rVT8hOCl4Xm8UuvA3llr66B\n" + "n8jO0L3YIxWs9lnsc6qwRW/n+676CkhPZpVkN2RCmhaY8SEW3YAwve91+T7ZQS4C\n" + "Qxvp2MVSRXrYbxVglS1h6bEE49av08Gb02ZZLie9jUaBEXfUXTP8msMCgYEAtp5U\n" + "svyudJIGsMgcEw8rEtD8GmBKwPluMiPRucF7loOiK35AM//IQla2uotJo5XBlEy+\n" + "LDi1wPSAM+LPJZZNdtJk8kQDgc6BIebwXoRXx91kAuqoBwwbwFs71AFgNngvzsDu\n" + "xvdcj9RDI0+ApijqGm755RbbTdyvStYr/SUAUdECgYEAmcw6rW7mOJukP8bWI9Va\n" + "VEBacQWmFflNITQ5SGjXp0ic5kGlzreMRQwTjgUVepSmBv5QIOhCtphz48JFBB9y\n" + "K3KWKrI51BCE/D/D5ZLJ6eim7TwMXG68R13g0oelffy9lATbP4LxnWUdI5GsQ77u\n" + "SsHzGj3R1VGWTxJ5vTu4EsECgYBhxcNzUPXWU5hhbcIaMjTNjjZrqMJdLy5giezv\n" + "lzekDjX1M1MMhBWj7ulGVuzGOJe73pqy8mndNQquvPBLH3258Es7qk52YSmiDRME\n" + "h7a3u0CgjyIHI+R3yGDv0QzCHPb7qzAsNqPIHc0USqyGScGNBX2luecQeOchGinT\n" + "DsxtAQKBgQC98EKayJQ9GkIsYsFjdUo72sXYjO7TipblC7GJa94CXm95VJwJjDPs\n" + "f6K4nqa8GIb91+/7FVfCQq13Jsg98INjHlRasX+UNtExElG6zKofNtJZ2a8uL/SB\n" + "dVO9lqnxiCQbQKqq5tCwKtrUuH/aydJOB3e7OrQQnWCX4/1J2E3tMA==\n" + "-----END RSA PRIVATE KEY-----\n";
        string pubKeyPkcs1 = "-----BEGIN RSA PUBLIC KEY-----\n" + "MIIBCgKCAQEAqdYxtRz5lVy+cqKjepXRst1AE2avUjrJvcb1WdPJm9F/U2JLm3XD\n" + "sRXJ4W63QGf121hXIdseXUftsUWlYj06D7ZIrwOPmE+zK40Il3PKEv6pekYL+VVh\n" + "EN4B0Fa3zowW4LgsnWFxGNX/QwEsxuA+MGaRoyWM2BqnG0gENMb9A0SGRsZJyr2N\n" + "+CNZa7CbvrJrrAEqS94UUJHTFQH/lDHTWX25b+kuQZAq5dn8xMZ1VGoWY31V6/5H\n" + "Rly0XwI58kTj3zUIbC1YIe8JsLrz9Qfc1zNXk4Xn4vLWnMf2QSCHOEod4sVVjUMW\n" + "cuegicWY1SS0GfMBLPKJGKIxLxOfjTIMMwIDAQAB\n" + "-----END RSA PUBLIC KEY-----\n";
        string privKeyTight = "-----BEGIN PRIVATE KEY-----\n" + "MIIEvgIBADANBgkqhkiG9w0BAQEFAASCBKgwggSkAgEAAoIBAQCp1jG1HPmVXL5y\n" + "oqN6ldGy3UATZq9SOsm9xvVZ08mb0X9TYkubdcOxFcnhbrdAZ/XbWFch2x5dR+2x\n" + "RaViPToPtkivA4+YT7MrjQiXc8oS/ql6Rgv5VWEQ3gHQVrfOjBbguCydYXEY1f9D\n" + "ASzG4D4wZpGjJYzYGqcbSAQ0xv0DRIZGxknKvY34I1lrsJu+smusASpL3hRQkdMV\n" + "Af+UMdNZfblv6S5BkCrl2fzExnVUahZjfVXr/kdGXLRfAjnyROPfNQhsLVgh7wmw\n" + "uvP1B9zXM1eThefi8tacx/ZBIIc4Sh3ixVWNQxZy56CJxZjVJLQZ8wEs8okYojEv\n" + "E5+NMgwzAgMBAAECggEABe5sTGSRD6pUuTD85jcW3IxL98fj4sp/nGUdnhMYPQNG\n" + "bLJHubIvMQWo+0dTY9ukA0Xei4wl6O2uKD0qcKsUVmzwG0ygiZoFXXjOqAHSbAwz\n" + "/W7QB3ErGdyAnuoOzH12ZXq8WoxT16FoCZfTT7Up9theL1IMZslN5+7OVsy5FJGt\n" + "Y+l0N8XUDrESgNfSGU1otvQO5DUZ0LAUIO6de7xxnIdZsdshXtHBkOU6FJT3x81t\n" + "+YMFk6wQxNNpUx5LpjJ9p1LZGmmYLPezDy+kaOQwAgIef/r3whZ/5hYsD5G9F9O1\n" + "8Dl4I5i3pYTa/1aIS3r03OJI/CrQ0uJnpBF5BUDygQKBgQDuFQWSuwobfPtUC74U\n" + "xiHrpn+fDqb2tVPyE4KXhebxS68DeWWvroGfyM7QvdgjFaz2WexzqrBFb+f7rvoK\n" + "SE9mlWQ3ZEKaFpjxIRbdgDC973X5PtlBLgJDG+nYxVJFethvFWCVLWHpsQTj1q/T\n" + "wZvTZlkuJ72NRoERd9RdM/yawwKBgQC2nlSy/K50kgawyBwTDysS0PwaYErA+W4y\n" + "I9G5wXuWg6IrfkAz/8hCVra6i0mjlcGUTL4sOLXA9IAz4s8llk120mTyRAOBzoEh\n" + "5vBehFfH3WQC6qgHDBvAWzvUAWA2eC/OwO7G91yP1EMjT4CmKOoabvnlFttN3K9K\n" + "1iv9JQBR0QKBgQCZzDqtbuY4m6Q/xtYj1VpUQFpxBaYV+U0hNDlIaNenSJzmQaXO\n" + "t4xFDBOOBRV6lKYG/lAg6EK2mHPjwkUEH3IrcpYqsjnUEIT8P8Plksnp6KbtPAxc\n" + "brxHXeDSh6V9/L2UBNs/gvGdZR0jkaxDvu5KwfMaPdHVUZZPEnm9O7gSwQKBgGHF\n" + "w3NQ9dZTmGFtwhoyNM2ONmuowl0vLmCJ7O+XN6QONfUzUwyEFaPu6UZW7MY4l7ve\n" + "mrLyad01Cq688EsffbnwSzuqTnZhKaINEwSHtre7QKCPIgcj5HfIYO/RDMIc9vur\n" + "MCw2o8gdzRRKrIZJwY0FfaW55xB45yEaKdMOzG0BAoGBAL3wQprIlD0aQixiwWN1\n" + "SjvaxdiM7tOKluULsYlr3gJeb3lUnAmMM+x/orieprwYhv3X7/sVV8JCrXcmyD3w\n" + "g2MeVFqxf5Q20TESUbrMqh820lnZry4v9IF1U72WqfGIJBtAqqrm0LAq2tS4f9rJ\n" + "0k4Hd7s6tBCdYJfj/UnYTe0w\n" + "-----END PRIVATE KEY-----";
        string pubKeyTight = "-----BEGIN PUBLIC KEY-----\n" + "MIIBIjANBgkqhkiG9w0BAQEFAAOCAQ8AMIIBCgKCAQEAqdYxtRz5lVy+cqKjepXR\n" + "st1AE2avUjrJvcb1WdPJm9F/U2JLm3XDsRXJ4W63QGf121hXIdseXUftsUWlYj06\n" + "D7ZIrwOPmE+zK40Il3PKEv6pekYL+VVhEN4B0Fa3zowW4LgsnWFxGNX/QwEsxuA+\n" + "MGaRoyWM2BqnG0gENMb9A0SGRsZJyr2N+CNZa7CbvrJrrAEqS94UUJHTFQH/lDHT\n" + "WX25b+kuQZAq5dn8xMZ1VGoWY31V6/5HRly0XwI58kTj3zUIbC1YIe8JsLrz9Qfc\n" + "1zNXk4Xn4vLWnMf2QSCHOEod4sVVjUMWcuegicWY1SS0GfMBLPKJGKIxLxOfjTIM\n" + "MwIDAQAB\n" + "-----END PUBLIC KEY-----";
        string encryptedPem = "-----BEGIN ENCRYPTED PRIVATE KEY-----\n" + "MIIFNTBfBgkqhkiG9w0BBQ0wUjAxBgkqhkiG9w0BBQwwJAQQZLbQZ8XCNUnQ9lKP\n" + "Fkt9cAICCAAwDAYIKoZIhvcNAgkFADAdBglghkgBZQMEASoEEOaa9Ra4S8hrEuT1\n" + "hwN1lwwEggTQP4muwtIeinlBonqLUDKrhn98HXZEhounZabJxcfYiQwCc1tZDeP0\n" + "Y6c2fuvxcpSYdWVMKpkpjDc5opI+FGI+MSSxO1Zqq3jiqh+kyjdR5BlXjuwfO7Iz\n" + "rbiK/AZX1gzmUCQWRS8jYT94chb2BEW8/kKQjoYeXndvS/XO9hX0K0AWOOxfiju2\n" + "ipS6dCsiDlA/ZQLKyH/zBLexjKKORJK/tvUi9TK0zj+BwJwF3yVB6xB7UYVnpq7C\n" + "8GE7xuZEJNJgq19iNkM4/a1YFx8uCB9ohaIXMGhPxNJA0IpV/emLsx9jMSUH2as2\n" + "SX1WRlJ+V4qN/QFrmFQLVW4XwMnqWfFhnu8URd7PYBSxxor4otYjbOasKHIvKHPh\n" + "/NPCNXQykf/vy97sZxgaraN6IP/zP5Jx30yonjCqT9ju/YEfCpJdUXoCHi4lEdwC\n" + "m50W8jlA4rUACBlQURGWDfIeTnTQrSVwn75bXRTyGFdq5Aa74/SfL888KYB6KR+C\n" + "n0Xr3WQqJJi9w3CqzpEF1uVFmscssELjYvXc2uONNVsQIPpjKPkgFH9Q7bSwU3Ru\n" + "kbeyBUR1F2P94D2R2ObS6TSWAOQf2hdr6EEZuLCCN50lGXj9gaafI9HkdBN5AW0U\n" + "1ux1OMDGG/nkjj2swbeuRPBS7/59IqnwEXbSMDCf6mYmRycCft0LsEokkn+3YNaW\n" + "P6Xx2r5cOJdETBnMkQ6G5Vt8GkNEWb9eBnDQt/7iReUA+rG/oPLTKgak2Oxk/ZE2\n" + "qZdpqQEuQZR5hojmQUKRvXcvR+pp9hoQi6v7eXVghDLUx6X8FxklNen5Zx01ywq/\n" + "PYJlSGyrgdzqtlX+UzDVkYfA/hNuOeA3V7Bp1MTyUXhR7v84B9eN+r3ftxsQjLpG\n" + "mBpE0fQxofxcftT5y2X/MjiRzcKaS4xgp7wKvY4vqGhhUfizPG6Oxr3LtqVKL65F\n" + "EascKsWDAqWz1V2ijnrg2NsOFHKA8b1/p8gbxUIdZzzwOzBaaqu8SHoKs2dZV8pf\n" + "ieM8MH6WY8i4STynQSDHevGX1IhUZkNwgfkSvjJVRAZ+zZ3Y/11Mz1xJQ9uEoSYG\n" + "9y+MDnu0BKYdaGJd3M7zGnpULiNJE2sflG7pWTcQazzyUhSBA6YwFAsuI5uyFkUQ\n" + "ebDoA0w6lIt/tKOiE8zt/4qhh3Yr7qpPK/zKc07JDGAEI4RXRpdDRukzrhPlbfHO\n" + "f6KQbgx1/tshUeKILlaql1IQDnqFXLOdaiwQh1BTPG4sVtX1jp+QZ4IoCAKHy2pW\n" + "D4qjoxxBFJ1gWlsH6R8wnExpe+IcDUGbb7nVKapk6eF3iUlsLnjpyOnVnDfH7l94\n" + "nTG5FBExAgKdzOxYGWDT81tBWXVtdvzUztSI/h+5FtkX0CpkfdYzOH9brG/bnBNy\n" + "AsGDaPfbqAA5YVjMDZugET5GNGc3/98eHz9teur7sbPZHkoKLjCfIPadiypf7WNb\n" + "bKcBsGriy1SKeOCllN+bD2WUav+DzJO1AFByyx7bnBaOzyMNMHwrP79odC2kI+vI\n" + "CZVzrt4reeqAbm/vptsM+T2zwfnqubTPAB5pkHLn7g0Z8J40Z0g8XE5Wq3vomOSJ\n" + "fMmr61gyDM1K/wvlSHoyre70A6jF/JO6+T4tYi1P+oYFwPBqvHbYbwM=\n" + "-----END ENCRYPTED PRIVATE KEY-----\n";
        string data = "Ferroan Q344 RSA test data";
        string wide = "Ferroan " + llChar(233) + llChar(255) + " " + llChar(26085);
        string lone = iwInt2Char(55296);
        string pair = iwInt2Char(55296) + iwInt2Char(56832);
        llSay(0, "sign_sha1 " + (string)(llSignRSA(data, privKey, "SHA1")));
        llSay(0, "sign_sha256 " + (string)(llSignRSA(data, privKey, "SHA256")));
        llSay(0, "sign_sha384 " + (string)(llSignRSA(data, privKey, "SHA384")));
        llSay(0, "sign_sha512 " + (string)(llSignRSA(data, privKey, "SHA512")));
        llSay(0, "sign_sha224 " + (string)(llSignRSA(data, privKey, "SHA224")));
        llSay(0, "sign_bad_algorithm " + (string)(llSignRSA(data, privKey, "NOPE")));
        llSay(0, "sign_empty_algorithm " + (string)(llSignRSA(data, privKey, "")));
        llSay(0, "sign_lower_algorithm " + (string)(llSignRSA(data, privKey, "sha384")));
        llSay(0, "sign_long_s_sha256 " + (string)(llSignRSA(data, privKey, llChar(383) + "ha256")));
        llSay(0, "sign_bad_pem " + (string)(llSignRSA(data, "not a pem", "SHA256")));
        llSay(0, "sign_empty_pem " + (string)(llSignRSA(data, "", "SHA256")));
        llSay(0, "sign_public_pem " + (string)(llSignRSA(data, pubKey, "SHA256")));
        llSay(0, "sign_mismatched_pem " + (string)(llSignRSA(data, mismatchedPem, "SHA256")));
        llSay(0, "sign_wide_sha256 " + (string)(llSignRSA(wide, privKey, "SHA256")));
        llSay(0, "sign_lone_surrogate " + (string)(llSignRSA(lone, privKey, "SHA256")));
        llSay(0, "sign_lone_surrogate_then_text " + (string)(llSignRSA(lone + "x", privKey, "SHA256")));
        llSay(0, "sign_surrogate_pair " + (string)(llSignRSA(pair, privKey, "SHA256")));
        llSay(0, "sign_empty_data " + (string)(llSignRSA("", privKey, "SHA256")));
        llSay(0, "sign_sha256_repeat " + (string)(llSignRSA(data, privKey, "SHA256")));
        llSay(0, "sign_one_line_body " + (string)(llSignRSA(data, privKeyOneLine, "SHA256")));
        llSay(0, "sign_width76 " + (string)(llSignRSA(data, privKeyWidth76, "SHA256")));
        llSay(0, "sign_trailing_text " + (string)(llSignRSA(data, privKey + "\ntrailing text after the block\n", "SHA256")));
        llSay(0, "sign_indented_body " + (string)(llSignRSA(data, privKeyIndented, "SHA256")));
        llSay(0, "sign_two_keys " + (string)(llSignRSA(data, privKey + pubKey, "SHA256")));
        llSay(0, "sign_pkcs1_private " + (string)(llSignRSA(data, privKeyPkcs1, "SHA256")));
        llSay(0, "sign_pkcs1_public " + (string)(llSignRSA(data, pubKeyPkcs1, "SHA256")));
        llSay(0, "sign_prefixed_marker " + (string)(llSignRSA(data, "key: " + privKey, "SHA256")));
        llSay(0, "sign_cr_before_marker " + (string)(llSignRSA(data, llChar(13) + privKey, "SHA256")));
        llSay(0, "sign_glued_before_marker " + (string)(llSignRSA(data, "key:" + privKey, "SHA256")));
        llSay(0, "sign_glued_after_end " + (string)(llSignRSA(data, privKeyTight + "|v2", "SHA256")));
        llSay(0, "sign_glued_one_after_end " + (string)(llSignRSA(data, privKeyTight + "|", "SHA256")));
        llSay(0, "sign_glued_block_then_valid " + (string)(llSignRSA(data, privKeyTight + "|v2\n" + privKey, "SHA256")));
        llSay(0, "sign_encrypted_plus_key " + (string)(llSignRSA(data, encryptedPem + privKey, "SHA256")));
        llSay(0, "sign_key_plus_encrypted " + (string)(llSignRSA(data, privKey + encryptedPem, "SHA256")));
        llSay(0, "sign_two_encrypted " + (string)(llSignRSA(data, encryptedPem + encryptedPem, "SHA256")));
        llSay(0, "sign_encrypted_only " + (string)(llSignRSA(data, encryptedPem, "SHA256")));
        llSay(0, "verify_sha1 " + (string)(llVerifyRSA(data, llSignRSA(data, privKey, "SHA1"), pubKey, "SHA1")));
        llSay(0, "verify_sha256 " + (string)(llVerifyRSA(data, llSignRSA(data, privKey, "SHA256"), pubKey, "SHA256")));
        llSay(0, "verify_sha384 " + (string)(llVerifyRSA(data, llSignRSA(data, privKey, "SHA384"), pubKey, "SHA384")));
        llSay(0, "verify_sha512 " + (string)(llVerifyRSA(data, llSignRSA(data, privKey, "SHA512"), pubKey, "SHA512")));
        llSay(0, "verify_sha224 " + (string)(llVerifyRSA(data, llSignRSA(data, privKey, "SHA256"), pubKey, "SHA224")));
        llSay(0, "verify_long_s_sha256 " + (string)(llVerifyRSA(data, llSignRSA(data, privKey, "SHA256"), pubKey, llChar(383) + "ha256")));
        llSay(0, "verify_bad_algorithm " + (string)(llVerifyRSA(data, "", pubKey, "NOPE")));
        llSay(0, "verify_bad_signature " + (string)(llVerifyRSA(data, "!!!", pubKey, "SHA256")));
        llSay(0, "verify_incomplete_b64 " + (string)(llVerifyRSA(data, "YQ", pubKey, "SHA256")));
        llSay(0, "verify_empty_signature " + (string)(llVerifyRSA(data, "", pubKey, "SHA256")));
        llSay(0, "verify_short_signature " + (string)(llVerifyRSA(data, "YWJj", pubKey, "SHA256")));
        llSay(0, "verify_bad_pem " + (string)(llVerifyRSA(data, "YWJj", "not a pem", "SHA256")));
        llSay(0, "verify_cross_algorithm " + (string)(llVerifyRSA(data, llSignRSA(data, privKey, "SHA384"), pubKey, "SHA256")));
        llSay(0, "verify_wrong_data " + (string)(llVerifyRSA(wide, llSignRSA(data, privKey, "SHA256"), pubKey, "SHA256")));
        llSay(0, "verify_private_pem " + (string)(llVerifyRSA(data, llSignRSA(data, privKey, "SHA256"), privKey, "SHA256")));
        llSay(0, "verify_data_is_key " + (string)(llVerifyRSA(pubKey, llSignRSA(data, privKey, "SHA256"), pubKey, "SHA256")));
        llSay(0, "verify_form_feed " + (string)(llVerifyRSA(data, llGetSubString(llSignRSA(data, privKey, "SHA256"), 0, 99) + llChar(12) + llGetSubString(llSignRSA(data, privKey, "SHA256"), 100, 10000), pubKey, "SHA256")));
        llSay(0, "verify_one_line_body " + (string)(llVerifyRSA(data, llSignRSA(data, privKey, "SHA256"), pubKeyOneLine, "SHA256")));
        llSay(0, "verify_width76 " + (string)(llVerifyRSA(data, llSignRSA(data, privKey, "SHA256"), pubKeyWidth76, "SHA256")));
        llSay(0, "verify_trailing_text " + (string)(llVerifyRSA(data, llSignRSA(data, privKey, "SHA256"), pubKey + "\ntrailing text\n", "SHA256")));
        llSay(0, "verify_indented_body " + (string)(llVerifyRSA(data, llSignRSA(data, privKey, "SHA256"), pubKeyIndented, "SHA256")));
        llSay(0, "verify_two_keys " + (string)(llVerifyRSA(data, llSignRSA(data, privKey, "SHA256"), pubKey + privKey, "SHA256")));
        llSay(0, "verify_pkcs1_public " + (string)(llVerifyRSA(data, llSignRSA(data, privKey, "SHA256"), pubKeyPkcs1, "SHA256")));
        llSay(0, "verify_pkcs1_private " + (string)(llVerifyRSA(data, llSignRSA(data, privKey, "SHA256"), privKeyPkcs1, "SHA256")));
        llSay(0, "verify_prefixed_marker " + (string)(llVerifyRSA(data, llSignRSA(data, privKey, "SHA256"), "key: " + pubKey, "SHA256")));
        llSay(0, "verify_cr_before_marker " + (string)(llVerifyRSA(data, llSignRSA(data, privKey, "SHA256"), llChar(13) + pubKey, "SHA256")));
        llSay(0, "verify_glued_before_marker " + (string)(llVerifyRSA(data, llSignRSA(data, privKey, "SHA256"), "key:" + pubKey, "SHA256")));
        llSay(0, "verify_glued_after_end " + (string)(llVerifyRSA(data, llSignRSA(data, privKey, "SHA256"), pubKeyTight + "|v2", "SHA256")));
        llSay(0, "verify_glued_one_after_end " + (string)(llVerifyRSA(data, llSignRSA(data, privKey, "SHA256"), pubKeyTight + "|", "SHA256")));
        llSay(0, "verify_glued_block_then_valid " + (string)(llVerifyRSA(data, llSignRSA(data, privKey, "SHA256"), pubKeyTight + "|v2\n" + pubKey, "SHA256")));
        llSay(0, "verify_encrypted_plus_key " + (string)(llVerifyRSA(data, llSignRSA(data, privKey, "SHA256"), encryptedPem + privKey, "SHA256")));
        llSay(0, "verify_key_plus_encrypted " + (string)(llVerifyRSA(data, llSignRSA(data, privKey, "SHA256"), privKey + encryptedPem, "SHA256")));
        llSay(0, "linear2srgb_zero " + (string)(V(llLinear2sRGB(<0.0,0.0,0.0>))));
        llSay(0, "linear2srgb_one " + (string)(V(llLinear2sRGB(<1.0,1.0,1.0>))));
        llSay(0, "linear2srgb_at_threshold " + (string)(V(llLinear2sRGB(<0.0031308,0.0031308,0.0031308>))));
        llSay(0, "linear2srgb_below_threshold " + (string)(V(llLinear2sRGB(<0.0031307,0.003,0.0>))));
        llSay(0, "linear2srgb_just_over_threshold " + (string)(V(llLinear2sRGB(<0.00313085,0.0031308,0.0031307>))));
        llSay(0, "linear2srgb_mid " + (string)(V(llLinear2sRGB(<0.5,0.25,0.1>))));
        llSay(0, "linear2srgb_under_zero " + (string)(V(llLinear2sRGB(<-0.5,-0.0031308,-1.0>))));
        llSay(0, "linear2srgb_over_one " + (string)(V(llLinear2sRGB(<1.5,2.0,1.0000001>))));
        llSay(0, "linear2srgb_neg_zero " + (string)(V(llLinear2sRGB(<-0.0,0.0,0.5>))));
        llSay(0, "linear2srgb_neg_zero_runtime " + (string)(V(llLinear2sRGB(<-1.0 * llSqrt(0.0),0.0,0.5>))));
        llSay(0, "linear2srgb_nan " + (string)(V(llLinear2sRGB(<llSqrt(-1.0),0.5,0.25>))));
        llSay(0, "linear2srgb_large " + (string)(V(llLinear2sRGB(<1.0e30,0.0,-1.0e30>))));
        llSay(0, "llsrgb2linear_zero " + (string)(V(llsRGB2Linear(<0.0,0.0,0.0>))));
        llSay(0, "llsrgb2linear_one " + (string)(V(llsRGB2Linear(<1.0,1.0,1.0>))));
        llSay(0, "llsrgb2linear_at_threshold " + (string)(V(llsRGB2Linear(<0.04045,0.04045,0.04045>))));
        llSay(0, "llsrgb2linear_below_threshold " + (string)(V(llsRGB2Linear(<0.04044,0.02,0.0>))));
        llSay(0, "llsrgb2linear_just_over_threshold " + (string)(V(llsRGB2Linear(<0.040455,0.04045,0.04044>))));
        llSay(0, "llsrgb2linear_mid " + (string)(V(llsRGB2Linear(<0.5,0.25,0.1>))));
        llSay(0, "llsrgb2linear_under_zero " + (string)(V(llsRGB2Linear(<-0.5,-0.04045,-1.0>))));
        llSay(0, "llsrgb2linear_over_one " + (string)(V(llsRGB2Linear(<1.5,2.0,1.0000001>))));
        llSay(0, "llsrgb2linear_nan " + (string)(V(llsRGB2Linear(<llSqrt(-1.0),0.5,0.25>))));
        llSay(0, "roundtrip_linear_srgb " + (string)(V(llLinear2sRGB(llsRGB2Linear(<0.5,0.25,0.75>)))));
        llSay(0, "roundtrip_srgb_linear " + (string)(V(llsRGB2Linear(llLinear2sRGB(<0.5,0.25,0.75>)))));
        llSay(0, "temp_999 " + (string)(V(osTemperature2sRGB(999.0))));
        llSay(0, "temp_1000 " + (string)(V(osTemperature2sRGB(1000.0))));
        llSay(0, "temp_1001 " + (string)(V(osTemperature2sRGB(1001.0))));
        llSay(0, "temp_1900 " + (string)(V(osTemperature2sRGB(1900.0))));
        llSay(0, "temp_2000 " + (string)(V(osTemperature2sRGB(2000.0))));
        llSay(0, "temp_6599 " + (string)(V(osTemperature2sRGB(6599.0))));
        llSay(0, "temp_6600 " + (string)(V(osTemperature2sRGB(6600.0))));
        llSay(0, "temp_20000 " + (string)(V(osTemperature2sRGB(20000.0))));
        llSay(0, "temp_40000 " + (string)(V(osTemperature2sRGB(40000.0))));
        llSay(0, "temp_40001 " + (string)(V(osTemperature2sRGB(40001.0))));
        llSay(0, "temp_nan " + (string)(V(osTemperature2sRGB(llSqrt(-1.0)))));
        llSay(0, "colorconvert_0_1 " + (string)(V(iwColorConvert(<0.2,0.4,0.6>, 0, 1))));
        llSay(0, "colorconvert_0_2 " + (string)(V(iwColorConvert(<0.2,0.4,0.6>, 0, 2))));
        llSay(0, "colorconvert_1_0 " + (string)(V(iwColorConvert(<0.2,0.4,0.6>, 1, 0))));
        llSay(0, "colorconvert_2_0 " + (string)(V(iwColorConvert(<0.2,0.4,0.6>, 2, 0))));
        llSay(0, "colorconvert_1_2 " + (string)(V(iwColorConvert(<0.2,0.4,0.6>, 1, 2))));
        llSay(0, "colorconvert_2_1 " + (string)(V(iwColorConvert(<0.2,0.4,0.6>, 2, 1))));
        llSay(0, "colorconvert_0_0 " + (string)(V(iwColorConvert(<0.2,0.4,0.6>, 0, 0))));
        llSay(0, "colorconvert_1_1 " + (string)(V(iwColorConvert(<0.2,0.4,0.6>, 1, 1))));
        llSay(0, "colorconvert_2_2 " + (string)(V(iwColorConvert(<0.2,0.4,0.6>, 2, 2))));
        llSay(0, "colorconvert_3_3 " + (string)(V(iwColorConvert(<0.2,0.4,0.6>, 3, 3))));
        llSay(0, "colorconvert_5_1 " + (string)(V(iwColorConvert(<0.2,0.4,0.6>, 5, 1))));
        llSay(0, "colorconvert_neg1_2 " + (string)(V(iwColorConvert(<0.2,0.4,0.6>, -1, 2))));
        llSay(0, "colorconvert_1_5 " + (string)(V(iwColorConvert(<0.2,0.4,0.6>, 1, 5))));
        llSay(0, "colorconvert_3_5 " + (string)(V(iwColorConvert(<0.2,0.4,0.6>, 3, 5))));
        llSay(0, "colorconvert_grey " + (string)(V(iwColorConvert(<0.5,0.5,0.5>, 0, 1))));
        llSay(0, "colorconvert_grey_hsv " + (string)(V(iwColorConvert(<0.5,0.5,0.5>, 0, 2))));
        llSay(0, "colorconvert_hsv_s_zero " + (string)(V(iwColorConvert(<0.3,0.0,0.7>, 2, 0))));
        llSay(0, "colorconvert_hsl_s_zero " + (string)(V(iwColorConvert(<0.3,0.0,0.7>, 1, 0))));
        llSay(0, "colorconvert_negative_max " + (string)(V(iwColorConvert(<-0.2,-0.4,-0.6>, 0, 1))));
        llSay(0, "colorconvert_zero_max " + (string)(V(iwColorConvert(<0.0,0.0,-1.0>, 0, 1))));
        llSay(0, "colorconvert_hue_wrap " + (string)(V(iwColorConvert(<1.2,0.5,0.5>, 1, 0))));
        llSay(0, "colorconvert_hue_six " + (string)(V(iwColorConvert(<1.0,0.5,0.5>, 2, 0))));
        llSay(0, "colorconvert_nan " + (string)(V(iwColorConvert(<llSqrt(-1.0),0.4,0.6>, 0, 1))));
        llSay(0, "colorconvert_roundtrip " + (string)(V(iwColorConvert(iwColorConvert(<0.2,0.4,0.6>, 0, 1), 1, 0))));
        llSay(0, "colorconvert_hsv_i0 " + (string)(V(iwColorConvert(<0.05,0.6,0.8>, 2, 0))));
        llSay(0, "colorconvert_hsv_i2 " + (string)(V(iwColorConvert(<0.35,0.6,0.8>, 2, 0))));
        llSay(0, "colorconvert_hsv_i3 " + (string)(V(iwColorConvert(<0.55,0.6,0.8>, 2, 0))));
        llSay(0, "colorconvert_hsv_i4 " + (string)(V(iwColorConvert(<0.75,0.6,0.8>, 2, 0))));
        llSay(0, "colorconvert_hsv_i5 " + (string)(V(iwColorConvert(<0.9,0.6,0.8>, 2, 0))));
        llSay(0, "colorconvert_hsv_over " + (string)(V(iwColorConvert(<1.2,0.6,0.8>, 2, 0))));
        llSay(0, "colorconvert_hsv_huge " + (string)(V(iwColorConvert(<4.0e8,0.6,0.8>, 2, 0))));
        llSay(0, "colorconvert_hsv_huge_neg " + (string)(V(iwColorConvert(<-4.0e8,0.6,0.8>, 2, 0))));
        llSay(0, "colorconvert_hsv_neg " + (string)(V(iwColorConvert(<-0.1,0.6,0.8>, 2, 0))));
        llSay(0, "colorconvert_hsv_nan " + (string)(V(iwColorConvert(<llSqrt(-1.0),0.6,0.8>, 2, 0))));
        llSay(0, "colorconvert_gmax_hsv " + (string)(V(iwColorConvert(<0.4,0.6,0.2>, 0, 2))));
        llSay(0, "colorconvert_gmax_hsl " + (string)(V(iwColorConvert(<0.4,0.6,0.2>, 0, 1))));
        llSay(0, "name_red " + (string)(V(iwNameToColor("Red"))));
        llSay(0, "name_red_lower " + (string)(V(iwNameToColor("red"))));
        llSay(0, "name_red_upper " + (string)(V(iwNameToColor("RED"))));
        llSay(0, "name_mixed_case " + (string)(V(iwNameToColor("aLiCeBlUe"))));
        llSay(0, "name_unknown " + (string)(V(iwNameToColor("NotAColour"))));
        llSay(0, "name_empty " + (string)(V(iwNameToColor(""))));
        llSay(0, "name_spaces_only " + (string)(V(iwNameToColor("   "))));
        llSay(0, "name_white_smoke " + (string)(V(iwNameToColor("White Smoke"))));
        llSay(0, "name_white_smoke_lower " + (string)(V(iwNameToColor("white smoke"))));
        llSay(0, "name_inner_space " + (string)(V(iwNameToColor("Re d"))));
        llSay(0, "name_padded " + (string)(V(iwNameToColor("  Red  "))));
        llSay(0, "name_tab " + (string)(V(iwNameToColor("Red" + llChar(9)))));
        llSay(0, "name_transparent " + (string)(V(iwNameToColor("Transparent"))));
        llSay(0, "name_grey " + (string)(V(iwNameToColor("Grey"))));
        llSay(0, "name_dark_grey " + (string)(V(iwNameToColor("Dark Grey"))));
        llSay(0, "name_gray " + (string)(V(iwNameToColor("Gray"))));
        llSay(0, "name_gray_lower " + (string)(V(iwNameToColor("gray"))));
        llSay(0, "name_graytext " + (string)(V(iwNameToColor("Gray Text"))));
        llSay(0, "name_dotnetgray " + (string)(V(iwNameToColor("Dot Net Gray"))));
        llSay(0, "name_last_entry " + (string)(V(iwNameToColor("RebeccaPurple"))));
        llSay(0, "name_first_entry " + (string)(V(iwNameToColor("ActiveBorder"))));
        llSay(0, "name_controllightlight " + (string)(V(iwNameToColor("ControlLightLight"))));
        llSay(0, "name_inactivecaption " + (string)(V(iwNameToColor("InactiveCaption"))));
        llSay(0, "name_windowframe " + (string)(V(iwNameToColor("WindowFrame"))));
        llSay(0, "name_beige " + (string)(V(iwNameToColor("Beige"))));
        llSay(0, "name_cadetblue " + (string)(V(iwNameToColor("CadetBlue"))));
        llSay(0, "name_darkblue " + (string)(V(iwNameToColor("DarkBlue"))));
        llSay(0, "name_darkorange " + (string)(V(iwNameToColor("DarkOrange"))));
        llSay(0, "name_darkviolet " + (string)(V(iwNameToColor("DarkViolet"))));
        llSay(0, "name_fuchsia " + (string)(V(iwNameToColor("Fuchsia"))));
        llSay(0, "name_honeydew " + (string)(V(iwNameToColor("Honeydew"))));
        llSay(0, "name_lawngreen " + (string)(V(iwNameToColor("LawnGreen"))));
        llSay(0, "name_lightpink " + (string)(V(iwNameToColor("LightPink"))));
        llSay(0, "name_limegreen " + (string)(V(iwNameToColor("LimeGreen"))));
        llSay(0, "name_mediumseagreen " + (string)(V(iwNameToColor("MediumSeaGreen"))));
        llSay(0, "name_moccasin " + (string)(V(iwNameToColor("Moccasin"))));
        llSay(0, "name_orchid " + (string)(V(iwNameToColor("Orchid"))));
        llSay(0, "name_pink " + (string)(V(iwNameToColor("Pink"))));
        llSay(0, "name_salmon " + (string)(V(iwNameToColor("Salmon"))));
        llSay(0, "name_slategray " + (string)(V(iwNameToColor("SlateGray"))));
        llSay(0, "name_turquoise " + (string)(V(iwNameToColor("Turquoise"))));
        llSay(0, "name_buttonhighlight " + (string)(V(iwNameToColor("ButtonHighlight"))));
        llSay(0, "name_long_s_sienna " + (string)(V(iwNameToColor(llChar(383) + "ienna"))));
        llSay(0, "name_kelvin_khaki " + (string)(V(iwNameToColor(llChar(8490) + "haki"))));
        llSay(0, "name_activecaption " + (string)(V(iwNameToColor("ActiveCaption"))));
        llSay(0, "name_activecaptiontext " + (string)(V(iwNameToColor("ActiveCaptionText"))));
        llSay(0, "name_appworkspace " + (string)(V(iwNameToColor("AppWorkspace"))));
        llSay(0, "name_control " + (string)(V(iwNameToColor("Control"))));
        llSay(0, "name_controldark " + (string)(V(iwNameToColor("ControlDark"))));
        llSay(0, "name_controldarkdark " + (string)(V(iwNameToColor("ControlDarkDark"))));
        llSay(0, "name_controllight " + (string)(V(iwNameToColor("ControlLight"))));
        llSay(0, "name_controltext " + (string)(V(iwNameToColor("ControlText"))));
        llSay(0, "name_desktop " + (string)(V(iwNameToColor("Desktop"))));
        llSay(0, "name_highlight " + (string)(V(iwNameToColor("Highlight"))));
        llSay(0, "name_highlighttext " + (string)(V(iwNameToColor("HighlightText"))));
        llSay(0, "name_hottrack " + (string)(V(iwNameToColor("HotTrack"))));
        llSay(0, "name_inactiveborder " + (string)(V(iwNameToColor("InactiveBorder"))));
        llSay(0, "name_inactivecaptiontext " + (string)(V(iwNameToColor("InactiveCaptionText"))));
        llSay(0, "name_info " + (string)(V(iwNameToColor("Info"))));
        llSay(0, "name_infotext " + (string)(V(iwNameToColor("InfoText"))));
        llSay(0, "name_menu " + (string)(V(iwNameToColor("Menu"))));
        llSay(0, "name_menutext " + (string)(V(iwNameToColor("MenuText"))));
        llSay(0, "name_scrollbar " + (string)(V(iwNameToColor("ScrollBar"))));
        llSay(0, "name_window " + (string)(V(iwNameToColor("Window"))));
        llSay(0, "name_windowtext " + (string)(V(iwNameToColor("WindowText"))));
        llSay(0, "name_buttonface " + (string)(V(iwNameToColor("ButtonFace"))));
        llSay(0, "name_buttonshadow " + (string)(V(iwNameToColor("ButtonShadow"))));
        llSay(0, "name_gradientactivecaption " + (string)(V(iwNameToColor("GradientActiveCaption"))));
        llSay(0, "name_gradientinactivecaption " + (string)(V(iwNameToColor("GradientInactiveCaption"))));
        llSay(0, "name_menubar " + (string)(V(iwNameToColor("MenuBar"))));
        llSay(0, "name_menuhighlight " + (string)(V(iwNameToColor("MenuHighlight"))));
    }
}
