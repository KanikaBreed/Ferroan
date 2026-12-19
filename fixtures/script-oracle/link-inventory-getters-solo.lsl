default
{
    state_entry()
    {
        llSay(0, "num_all " + "[" + (string)iwGetLinkInventoryNumber(0, -1) + "]");
        llSay(0, "num_texture " + "[" + (string)iwGetLinkInventoryNumber(0, 0) + "]");
        llSay(0, "num_notecard " + "[" + (string)iwGetLinkInventoryNumber(0, 7) + "]");
        llSay(0, "num_sound " + "[" + (string)iwGetLinkInventoryNumber(0, 1) + "]");
        llSay(0, "num_script " + "[" + (string)iwGetLinkInventoryNumber(0, 10) + "]");
        llSay(0, "num_missing_type " + "[" + (string)iwGetLinkInventoryNumber(0, 999) + "]");
        llSay(0, "type_texture " + "[" + (string)iwGetLinkInventoryType(0, "a") + "]");
        llSay(0, "type_first " + "[" + (string)iwGetLinkInventoryType(0, "1st") + "]");
        llSay(0, "type_notecard " + "[" + (string)iwGetLinkInventoryType(0, "Q557Card") + "]");
        llSay(0, "type_sound " + "[" + (string)iwGetLinkInventoryType(0, "Q557Snd") + "]");
        llSay(0, "type_landmark " + "[" + (string)iwGetLinkInventoryType(0, "Q557Land") + "]");
        llSay(0, "type_object " + "[" + (string)iwGetLinkInventoryType(0, "Q557Mask") + "]");
        llSay(0, "type_animation " + "[" + (string)iwGetLinkInventoryType(0, "Q557Anim") + "]");
        llSay(0, "type_script " + "[" + (string)iwGetLinkInventoryType(0, "Q557Script") + "]");
        llSay(0, "type_missing " + "[" + (string)iwGetLinkInventoryType(0, "Q557Nope") + "]");
        llSay(0, "type_exact_case " + "[" + (string)iwGetLinkInventoryType(0, "A") + "]");
        llSay(0, "mask_base " + "[" + (string)iwGetLinkInventoryPermMask(0, "Q557Mask", 0) + "]");
        llSay(0, "mask_current " + "[" + (string)iwGetLinkInventoryPermMask(0, "Q557Mask", 1) + "]");
        llSay(0, "mask_group " + "[" + (string)iwGetLinkInventoryPermMask(0, "Q557Mask", 2) + "]");
        llSay(0, "mask_everyone " + "[" + (string)iwGetLinkInventoryPermMask(0, "Q557Mask", 3) + "]");
        llSay(0, "mask_next " + "[" + (string)iwGetLinkInventoryPermMask(0, "Q557Mask", 4) + "]");
        llSay(0, "mask_invalid " + "[" + (string)iwGetLinkInventoryPermMask(0, "Q557Mask", 5) + "]");
        llSay(0, "mask_negative " + "[" + (string)iwGetLinkInventoryPermMask(0, "Q557Mask", -1) + "]");
        llSay(0, "mask_missing_item " + "[" + (string)iwGetLinkInventoryPermMask(0, "Q557Nope", 0) + "]");
        llSay(0, "name_tex_0 " + "[" + iwGetLinkInventoryName(0, 0, 0) + "]");
        llSay(0, "name_tex_1 " + "[" + iwGetLinkInventoryName(0, 0, 1) + "]");
        llSay(0, "name_tex_2 " + "[" + iwGetLinkInventoryName(0, 0, 2) + "]");
        llSay(0, "name_tex_3 " + "[" + iwGetLinkInventoryName(0, 0, 3) + "]");
        llSay(0, "name_tex_past " + "[" + iwGetLinkInventoryName(0, 0, 4) + "]");
        llSay(0, "name_tex_99 " + "[" + iwGetLinkInventoryName(0, 0, 99) + "]");
        llSay(0, "name_tex_neg " + "[" + iwGetLinkInventoryName(0, 0, -1) + "]");
        llSay(0, "name_all_first " + "[" + iwGetLinkInventoryName(0, -1, 0) + "]");
        llSay(0, "name_all_last " + "[" + iwGetLinkInventoryName(0, -1, 9) + "]");
        llSay(0, "name_notecard " + "[" + iwGetLinkInventoryName(0, 7, 0) + "]");
        llSay(0, "name_missing_type " + "[" + iwGetLinkInventoryName(0, 5, 0) + "]");
        llSay(0, "prim_last_owner " + "[" + (string)iwGetLastOwner() + "]");
        llSay(0, "desc_card " + "[" + iwGetLinkInventoryDesc(0, "Q557Card") + "]");
        llSay(0, "desc_missing " + "[" + iwGetLinkInventoryDesc(0, "Q557Nope") + "]");
        llSay(0, "item_last_owner " + "[" + (string)iwGetLinkInventoryLastOwner(0, "Q557Card") + "]");
        llSay(0, "item_last_owner_script " + "[" + (string)iwGetLinkInventoryLastOwner(0, "Q557Script") + "]");
        llSay(0, "item_last_owner_missing " + "[" + (string)iwGetLinkInventoryLastOwner(0, "Q557Nope") + "]");
    }
}
