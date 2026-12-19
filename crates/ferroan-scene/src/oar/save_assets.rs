// Copyright (c) Contributors, http://opensimulator.org/
// See CONTRIBUTORS.TXT for a full list of copyright holders.
//
// Redistribution and use in source and binary forms, with or without
// modification, are permitted provided that the following conditions are met:
//     * Redistributions of source code must retain the above copyright
//       notice, this list of conditions and the following disclaimer.
//     * Redistributions in binary form must reproduce the above copyright
//       notice, this list of conditions and the following disclaimer in the
//       documentation and/or other materials provided with the distribution.
//     * Neither the name of the OpenSimulator Project nor the
//       names of its contributors may be used to endorse or promote products
//       derived from this software without specific prior written permission.
//
// THIS SOFTWARE IS PROVIDED BY THE DEVELOPERS ``AS IS'' AND ANY
// EXPRESS OR IMPLIED WARRANTIES, INCLUDING, BUT NOT LIMITED TO, THE IMPLIED
// WARRANTIES OF MERCHANTABILITY AND FITNESS FOR A PARTICULAR PURPOSE ARE
// DISCLAIMED. IN NO EVENT SHALL THE CONTRIBUTORS BE LIABLE FOR ANY
// DIRECT, INDIRECT, INCIDENTAL, SPECIAL, EXEMPLARY, OR CONSEQUENTIAL DAMAGES
// (INCLUDING, BUT NOT LIMITED TO, PROCUREMENT OF SUBSTITUTE GOODS OR SERVICES;
// LOSS OF USE, DATA, OR PROFITS; OR BUSINESS INTERRUPTION) HOWEVER CAUSED AND
// ON ANY THEORY OF LIABILITY, WHETHER IN CONTRACT, STRICT LIABILITY, OR TORT
// (INCLUDING NEGLIGENCE OR OTHERWISE) ARISING IN ANY WAY OUT OF THE USE OF THIS
// SOFTWARE, EVEN IF ADVISED OF THE POSSIBILITY OF SUCH DAMAGE.
//
// Ported to Rust for Ferroan from
//   Source/OpenSim.Region.Framework/Scenes/UuidGatherer.cs
//     (ToSkip 53–222, AddGathered 293–318, AddForInspection(uuid) 325–350,
//      AddForInspection(sceneObject) 361–476, GatherNext 482–494, GatherAll
//      500–524, GetAssetUuids 538–642, AddForInspection(uuid, type)
//      644–687, RecordTextureEntryAssetUuids 692–704, RecordMaterialsUuids
//      711–766, GetAsset 775–778, RecordEmbeddedAssetDataUuids 785–842,
//      getxmlNode 927–954, TryGetxmlUUIDValue 956–991, TryGetXMLBinary
//      993–1014, RecordSceneObjectAssetUuids 1039–1224, RecordMaterialAssetUuids
//      1289–1309)
//   Source/OpenSim.Region.CoreModules/World/Archiver/AssetsArchiver.cs
//     (WriteAsset 64–68, WriteData 120–140)
//   Source/OpenSim.Region.CoreModules/World/Archiver/AssetsRequest.cs
//     (Execute 118–198, PostProcess 227–236)
//   Source/OpenSim.Region.CoreModules/World/Archiver/ArchiveWriteRequest.cs
//     (ArchiveOneRegion's terrain-texture, PBR, environment and parcel-media
//      block 299–338)
//   Source/OpenSim.Framework.Serialization/ArchiveConstants.cs
//     (ASSETS_PATH 45, ASSET_EXTENSION_SEPARATOR 85,
//      ASSET_TYPE_TO_EXTENSION 100–126)
//   Source/OpenSim.Framework/Constants.cs (DefaultMaterial 81–82)
//   Source/OpenSim.Framework/RegionSettings.cs (DEFAULT_TERRAIN_TEXTURE_1..4
//     109–112, DEFAULT_TERRAIN_PBR_1..4 114–117)
//   Source/OpenSim.Framework/Util.cs (AddToGatheredIds 3704–3709, through
//     crate::sky::GatheredAssets)
//   OpenSim-NGC/OpenSim-Tranquillity @ 7dbaf74dd6d4c520d31875b7e37a31fade29323a
// Ferroan changes: Copyright (c) 2026 Ferroan contributors,
// SPDX-License-Identifier: MIT

//! The `assets/` members a saved OAR holds (P5.65).
//!
//! [`UuidGatherer`] is `Scenes/UuidGatherer.cs`: the asset ids the archived
//! scene objects reach, gathered the way the pin gathers them — the skip list,
//! the zero and already-failed refusals and their counters, the queue, and the
//! recursion into the assets each gathered id names. [`asset_member_path`] is
//! `AssetsArchiver.WriteData`, which names the member an asset is written
//! under, and [`UuidGatherer::report`] is what the gather and
//! `AssetsRequest.Execute` record.
//!
//! `ArchiveWriteRequest.Save` (186–200) writes the asset members only when
//! `SaveAssets` is set, and `ArchiveOneRegion`'s object walk gathers only
//! inside the same test (256), so [`save::member_plan`] takes the gathered ids
//! and adds no `assets/` member at all for `--noassets`.
//!
//! [`gather_region_assets`] is the block beside the object walk
//! (`ArchiveWriteRequest.cs` 299–338), and it is not inside that test: the
//! terrain textures and parcel `MediaID` are the pin's direct dictionary
//! writes, the terrain PBR ids go through the gatherer's inspection queue and
//! the block's own `GatherAll` (326) fetches them, and the region and parcel
//! environments write through [`crate::sky::GatheredAssets`], which is
//! `Util.AddToGatheredIds` — a zero id skipped, no skip-list check, because
//! the pin's dictionary writes consult neither. Under `--noassets` the fetch
//! still happens and the writes still land; `save_oar` is what drops the list.
//!
//! Three of the pin's six recursive scanners are not ported, and the reasons
//! are recorded in [found/Q679.md](../../../../docs/found/Q679.md): the
//! wearable, gesture and notecard scans read their input through
//! `osUTF8Slice`, which the pin takes from the `OpenMetaverse.StructuredData`
//! assembly and not from its own source tree, and the notecard scan
//! additionally needs `SLUtil.GetEmbeddedAssetIDs`'s `getField`, `deMoronize`
//! and `Util.GetUUIDsOnString`. The particle-system texture is not read
//! either: Ferroan's `particles.rs` writes a system's bytes and has no reader
//! for them, so the pin's `Primitive.ParticleSystem(byte[], int)` has no
//! counterpart here.

use std::collections::{HashMap, HashSet, VecDeque};

use uuid::Uuid;

use ferroan_diag::{
    Kind, OAR_SAVE_ASSET_BYTES, OAR_SAVE_ASSET_MEMBERS, OAR_SAVE_MEMBER_BYTES, refuse,
};

use crate::objects::{ObjectGroup, ObjectPart};
use crate::prim_appearance::{number_of_sides, parsed_entry};
use crate::sky::GatheredAssets;
use crate::viewer_environment::ViewerEnvironment;
use crate::xml;

use super::save::{
    MAX_SAVE_ASSET_BYTES, MAX_SAVE_ASSET_MEMBERS, MAX_SAVE_MEMBER_BYTES, OAR_ROUTE, SaveError,
};

/// `AssetType.Texture` (UuidGatherer.cs 400, and the extension table's
/// `_texture.jp2`).
pub const TEXTURE: i8 = 0;
/// `AssetType.Sound`.
pub const SOUND: i8 = 1;
/// `AssetType.CallingCard`.
pub const CALLING_CARD: i8 = 2;
/// `AssetType.Landmark`.
pub const LANDMARK: i8 = 3;
/// `AssetType.Clothing`.
pub const CLOTHING: i8 = 5;
/// `AssetType.Object`.
pub const OBJECT: i8 = 6;
/// `AssetType.Notecard`.
pub const NOTECARD: i8 = 7;
/// `AssetType.Folder`.
pub const FOLDER: i8 = 8;
/// `AssetType.LSLText`.
pub const LSL_TEXT: i8 = 10;
/// `AssetType.LSLBytecode`.
pub const LSL_BYTECODE: i8 = 11;
/// `AssetType.TextureTGA`.
pub const TEXTURE_TGA: i8 = 12;
/// `AssetType.Bodypart`.
pub const BODYPART: i8 = 13;
/// `AssetType.SoundWAV`.
pub const SOUND_WAV: i8 = 17;
/// `AssetType.ImageTGA`.
pub const IMAGE_TGA: i8 = 18;
/// `AssetType.ImageJPEG`.
pub const IMAGE_JPEG: i8 = 19;
/// `AssetType.Animation`.
pub const ANIMATION: i8 = 20;
/// `AssetType.Gesture`.
pub const GESTURE: i8 = 21;
/// `AssetType.Simstate`.
pub const SIMSTATE: i8 = 22;
/// `AssetType.Mesh`.
pub const MESH: i8 = 49;
/// `AssetType.Settings`.
pub const SETTINGS: i8 = 56;
/// `AssetType.Material`.
pub const MATERIAL: i8 = 57;
/// `AssetType.OSMaterial`.
pub const OS_MATERIAL: i8 = -2;
/// `AssetType.Unknown`, which `AssetsRequest.Execute` (164–168) rewrites.
pub const UNKNOWN: i8 = -1;

/// `SceneObjectPart.invalidCollisionSoundUUID` (SceneObjectPart.cs 1666),
/// which `AddForInspection(sceneObject)` (UuidGatherer.cs 425) refuses beside
/// the zero id. `ToSkip` already holds it, so the test never refuses an id the
/// skip list would not.
const INVALID_COLLISION_SOUND: Uuid = Uuid::from_bytes([
    0xff, 0xff, 0xff, 0xff, 0xff, 0xff, 0xff, 0xff, 0xff, 0xff, 0xff, 0xff, 0xff, 0xff, 0xff, 0xff,
]);

/// `Constants.DefaultMaterialID` (Constants.cs 81–82), the entry after the
/// 166 literals `ToSkip` lists.
const DEFAULT_MATERIAL_ID: &str = "968cbad0-4dad-d64e-71b5-72bf13ad051a";

/// `UuidGatherer.ToSkip` (53–222): the 166 ids the pin lists as literals and
/// `Constants.DefaultMaterialID`. Read off the pin's own text rather than
/// transcribed, so a typo cannot pass for the list.
const TO_SKIP: &[&str] = &[
    "11111111-1111-0000-0000-000100bba000",
    "5a9f4a74-30f2-821c-b88d-70499d3e7183",
    "ae2de45c-d252-50b8-5c6e-19f39ce79317",
    "24daea5f-0539-cfcf-047f-fbc40b2786ba",
    "52cc6bb6-2ee5-e632-d3ad-50197b1dcb8a",
    "43529ce8-7faa-ad92-165a-bc4078371687",
    "09aac1fb-6bce-0bee-7d44-caac6dbb6c63",
    "ff62763f-d60a-9855-890b-0c96f8f8cd98",
    "8e915e25-31d1-cc95-ae08-d58a47488251",
    "9742065b-19b5-297c-858a-29711d539043",
    "03642e83-2bd1-4eb9-34b4-4c47ed586d2d",
    "edd51b77-fc10-ce7a-4b3d-011dfc349e4f",
    "44e87126-e794-4ded-05b3-7c42da3d5cdb",
    "3d6181b0-6a4b-97ef-18d8-722652995cf1",
    "b4ba225c-373f-446d-9f7e-6cb7b5cf9b3d",
    "d2114404-dd59-4a4d-8e6c-49359e91bbf0",
    "c228d1cf-4b5d-4ba8-84f4-899a0796aa97",
    "e97cf410-8e61-7005-ec06-629eba4cd1fb",
    "38b86f85-2575-52a9-a531-23108d8da837",
    "8dcd4a48-2d37-4909-9f78-f7a9eb4ef903",
    "3c59f7fe-9dc8-47f9-8aaf-a9dd1fbc3bef",
    "0bc58228-74a0-7e83-89bc-5c23464bcec5",
    "63338ede-0037-c4fd-855b-015d77112fc8",
    "303cd381-8560-7579-23f1-f0a880799740",
    "53a2f406-4895-1d13-d541-d2e3b86bc19c",
    "822ded49-9a6c-f61c-cb89-6df54f42cdf4",
    "6b61c8e8-4747-0d75-12d7-e49ff207a4ca",
    "b5b4a67d-0aee-30d2-72cd-77b333e932ef",
    "46bb4359-de38-4ed8-6a22-f1f52fe8f506",
    "3147d815-6338-b932-f011-16b56d9ac18b",
    "ea633413-8006-180a-c3ba-96dd1d756720",
    "5747a48e-073e-c331-f6f3-7c2149613d3e",
    "fd037134-85d4-f241-72c6-4f42164fedee",
    "c4ca6188-9127-4f31-0158-23c4e2f93304",
    "18b3a4b5-b463-bd48-e4b6-71eaac76c515",
    "db84829b-462c-ee83-1e27-9bbee66bd624",
    "b906c4ba-703b-1940-32a3-0c7f7d791510",
    "82e99230-c906-1403-4d9c-3889dd98daba",
    "349a3801-54f9-bf2c-3bd0-1ac89772af01",
    "efcf670c-2d18-8128-973a-034ebc806b67",
    "9b0c1c4e-8ac7-7969-1494-28c874c4f668",
    "9ba1c942-08be-e43a-fb29-16ad440efc50",
    "201f3fdf-cb1f-dbec-201f-7333e328ae7c",
    "47f5f6fb-22e5-ae44-f871-73aaaf4a6022",
    "92624d3e-1068-f1aa-a5ec-8244585193ed",
    "038fcec9-5ebd-8a8e-0e2e-6e71a0a1ac53",
    "6883a61a-b27b-5914-a61e-dda118a9ee2c",
    "b68a3d7c-de9e-fc87-eec8-543d787e5b0d",
    "928cae18-e31d-76fd-9cc9-2f55160ff818",
    "30047778-10ea-1af7-6881-4db7a3a5a114",
    "951469f4-c7b2-c818-9dee-ad7eea8c30b7",
    "4bd69a1d-1114-a0b4-625f-84e0a5237155",
    "cd28b69b-9c95-bb78-3f94-8d605ff1bb12",
    "a54d8ee2-28bb-80a9-7f0c-7afbbe24a5d6",
    "b0dc417c-1f11-af36-2e80-7e7489fa7cdc",
    "57abaae6-1d17-7b1b-5f98-6d11a6411276",
    "0f86e355-dd31-a61c-fdb0-3a96b9aad05f",
    "514af488-9051-044a-b3fc-d4dbf76377c6",
    "aa2df84d-cf8f-7218-527b-424a52de766e",
    "1a03b575-9634-b62a-5767-3a679e81f4de",
    "214aa6c1-ba6a-4578-f27c-ce7688f61d0d",
    "d535471b-85bf-3b4d-a542-93bea4f59d33",
    "d4416ff1-09d3-300f-4183-1b68a19b9fc1",
    "0b8c8211-d78c-33e8-fa28-c51a9594e424",
    "fee3df48-fa3d-1015-1e26-a205810e3001",
    "1e8d90cc-a84e-e135-884c-7c82c8b03a14",
    "62570842-0950-96f8-341c-809e65110823",
    "d63bc1f9-fc81-9625-a0c6-007176d82eb7",
    "f76cda94-41d4-a229-2872-e0296e58afe1",
    "eb6ebfb2-a4b3-a19c-d388-4dd5c03823f7",
    "a351b1bc-cc94-aac2-7bea-a7e6ebad15ef",
    "b7c7c833-e3d3-c4e3-9fc0-131237446312",
    "728646d9-cc79-08b2-32d6-937f0a835c24",
    "835965c6-7f2f-bda2-5deb-2478737f91bf",
    "b92ec1a5-e7ce-a76b-2b05-bcdb9311417e",
    "da020525-4d94-59d6-23d7-81fdebf33148",
    "9c05e5c7-6f07-6ca4-ed5a-b230390c3950",
    "666307d9-a860-572d-6fd4-c3ab8865c094",
    "85995026-eade-5d78-d364-94a64512cb66",
    "f5fc7433-043d-e819-8298-f519a119b688",
    "d60c41d2-7c24-7074-d3fa-6101cea22a51",
    "c1bc7f36-3ba0-d844-f93c-93be945d644f",
    "7db00ccd-f380-f3ee-439d-61968ec69c8a",
    "aec4610c-757f-bc4e-c092-c6e9caf18daf",
    "2b5a38b2-5e00-3a97-a495-4c826bc443e6",
    "9b29cd61-c45b-5689-ded2-91756b8d76a9",
    "ef62d355-c815-4816-2474-b1acc21094a6",
    "8b102617-bcba-037b-86c1-b76219f90c88",
    "efdc1727-8b8a-c800-4077-975fc27ee2f2",
    "3d94bad0-c55b-7dcc-8763-033c59405d33",
    "7570c7b5-1f22-56dd-56ef-a9168241bbb6",
    "4ae8016b-31b9-03bb-c401-b1ea941db41d",
    "20f063ea-8306-2562-0b07-5c853b37b31e",
    "62c5de58-cb33-5743-3d07-9e4cd4352864",
    "5ea3991f-c293-392e-6860-91dfa01278a3",
    "2305bd75-1ca9-b03b-1faa-b176b8a8c49e",
    "709ea28e-1573-c023-8bf8-520c8bc637fa",
    "19999406-3a3a-d58c-a2ac-d72e555dcf51",
    "7a17b059-12b2-41b1-570a-186368b6aa6f",
    "ca5b3f14-3194-7a2b-c894-aa699b718d1f",
    "f4f00d6e-b9fe-9292-f4cb-0ae06ea58d57",
    "08464f78-3a8e-2944-cba5-0c94aff3af29",
    "315c3a41-a5f3-0ba4-27da-f893f769e69b",
    "5a977ed9-7f72-44e9-4c4c-6e913df8ae74",
    "d83fa0e5-97ed-7eb2-e798-7bd006215cb4",
    "f061723d-0a18-754f-66ee-29a44795a32f",
    "eefc79be-daae-a239-8c04-890f5d23654a",
    "b312b10e-65ab-a0a4-8b3c-1326ea8e3ed9",
    "17c024cc-eef2-f6a0-3527-9869876d7752",
    "ec952cca-61ef-aa3b-2789-4d1344f016de",
    "7a4e87fe-de39-6fcb-6223-024b00893244",
    "f3300ad9-3462-1d07-2044-0fef80062da0",
    "c8e42d32-7310-6906-c903-cab5d4a34656",
    "36f81a92-f076-5893-dc4b-7c3795e487cf",
    "49aea43b-5ac3-8a44-b595-96100af0beda",
    "35db4f7e-28c2-6679-cea9-3ee108f7fc7f",
    "0836b67f-7f7b-f37b-c00a-460dc1521f5a",
    "42dd95d5-0bc6-6392-f650-777304946c0f",
    "16803a9f-5140-e042-4d7b-d28ba247c325",
    "05ddbff8-aaa9-92a1-2b74-8fe77a29b445",
    "1ab1b236-cd08-21e6-0cbc-0d923fc6eca2",
    "0eb702e2-cc5a-9a88-56a5-661a55c0676a",
    "cd7668a6-7011-d7e2-ead8-fc69eff1a104",
    "e04d450d-fdb5-0432-fd68-818aaf5935f8",
    "6bd01860-4ebd-127a-bb3d-d1427e8e0c42",
    "70ea714f-3a97-d742-1b01-590a8fcd1db5",
    "1a5fe8ac-a804-8a5d-7cbd-56bd83184568",
    "b1709c8d-ecd3-54a1-4f28-d55ac0840782",
    "245f3c54-f1c0-bf2e-811f-46d8eeb386e7",
    "1c7600d6-661f-b87b-efe2-d7421eb93c86",
    "1a2bd58e-87ff-0df8-0b4c-53e047b0bb6e",
    "a8dee56f-2eae-9e7a-05a2-6fb92b97e21e",
    "f2bed5f9-9d44-39af-b0cd-257b2a17fe40",
    "d2f2ee58-8ad1-06c9-d8d3-3827ba31567a",
    "6802d553-49da-0778-9f85-1599a2266526",
    "0a9fb970-8b44-9114-d3a9-bf69cfe804d6",
    "eae8905b-271a-99e2-4c0e-31106afd100c",
    "2408fe9e-df1d-1d7d-f4ff-1384fa7b350f",
    "3da1d753-028a-5446-24f3-9c9b856d9422",
    "15468e00-3400-bb66-cecc-646d7c14458e",
    "370f3a20-6ca6-9971-848c-9a01bc42ae3c",
    "42b46214-4b44-79ae-deb8-0df61424ff4b",
    "f22fed8b-a5ed-2c93-64d5-bdd8b93c889f",
    "80700431-74ec-a008-14f8-77575e73693f",
    "1cb562b0-ba21-2202-efb3-30f82cdf9595",
    "41426836-7437-7e89-025d-0aa4d10f1d69",
    "313b9881-4302-73c0-c7d0-0e7a36b6c224",
    "85428680-6bf9-3e64-b489-6f81087c24bd",
    "5c682a95-6da4-a463-0bf6-0f5b7be129d1",
    "11000694-3f41-adc2-606b-eee1d66f3724",
    "aa134404-7dac-7aca-2cba-435f9db875ca",
    "83ff59fe-2346-f236-9009-4e3608af64c1",
    "56e0ba0d-4a9f-7f27-6117-32f2ebbf6135",
    "2d6daa51-3192-6794-8e2e-a15f8338ec30",
    "c541c47f-e0c0-058b-ad1a-d6ae3a4584d9",
    "6ed24bd8-91aa-4b12-ccc7-c97c857ab4e0",
    "33339176-7ddc-9397-94a4-bf3403cbc8f5",
    "7693f268-06c7-ea71-fa21-2b30d6533f8f",
    "b1ed7982-c68e-a982-7561-52a88a5298c0",
    "869ecdad-a44b-671e-3266-56aef2e3ac2e",
    "c0c4030f-c02b-49de-24ba-2331f43fe41c",
    "9f496bd2-589a-709f-16cc-69bf7df1d36c",
    "15dd911d-be82-2856-26db-27659b142875",
    "b8c8b2a3-9008-1771-3bfc-90924955ab2d",
    "42ecd00b-9947-a97c-400a-bbc9174c7aeb",
    "ffffffff-ffff-ffff-ffff-ffffffffffff",
];

/// `ToSkip`, as the set the pin's `HashSet<UUID>.Contains` answers.
fn skip_set() -> HashSet<Uuid> {
    let mut set = HashSet::with_capacity(TO_SKIP.len() + 1);
    for text in TO_SKIP.iter().chain([DEFAULT_MATERIAL_ID].iter()) {
        if let Ok(id) = Uuid::parse_str(text) {
            set.insert(id);
        }
    }
    set
}

/// `ArchiveConstants.ASSET_TYPE_TO_EXTENSION` (100–126), the extension each
/// asset type is stored under, in the order `ArchiveConstants`'s static
/// initialiser fills them. Every key is distinct, as a
/// `Dictionary<sbyte, string>` with a repeated key would not be.
const ASSET_TYPE_TO_EXTENSION: &[(i8, &str)] = &[
    (ANIMATION, "_animation.bvh"),
    (BODYPART, "_bodypart.txt"),
    (CALLING_CARD, "_callingcard.txt"),
    (CLOTHING, "_clothing.txt"),
    (FOLDER, "_folder.txt"),
    (GESTURE, "_gesture.txt"),
    (IMAGE_JPEG, "_image.jpg"),
    (IMAGE_TGA, "_image.tga"),
    (LANDMARK, "_landmark.txt"),
    (LSL_BYTECODE, "_bytecode.lso"),
    (LSL_TEXT, "_script.lsl"),
    (MESH, "_mesh.llmesh"),
    (NOTECARD, "_notecard.txt"),
    (OBJECT, "_object.xml"),
    (SIMSTATE, "_simstate.bin"),
    (SOUND, "_sound.ogg"),
    (SOUND_WAV, "_sound.wav"),
    (TEXTURE, "_texture.jp2"),
    (TEXTURE_TGA, "_texture.tga"),
    (OS_MATERIAL, "_material.xml"),
    (SETTINGS, "_settings.bin"),
    (MATERIAL, "_prmat.dat"),
];

/// `ArchiveConstants.ASSET_TYPE_TO_EXTENSION.TryGetValue` (AssetsArchiver.cs
/// 125).
fn extension_for(type_code: i8) -> Option<&'static str> {
    ASSET_TYPE_TO_EXTENSION
        .iter()
        .find(|(code, _)| *code == type_code)
        .map(|(_, extension)| *extension)
}

/// `AssetsArchiver.WriteData` (120–134): the member an asset is written under.
///
/// `ArchiveConstants.ASSETS_PATH` is `assets/`, the name is the asset's
/// `FullID` and then its type's extension with `ASSET_EXTENSION_SEPARATOR`
/// (`_`) leading it. A type the table does not know is written with no
/// extension at all, and the `else` branch (131–133) logs
/// `[ARCHIVER]: Unrecognized asset type {0} with uuid {1}. This asset will be
/// saved but may not load` and writes the member anyway, so this answers
/// `false` beside the path and [`request_assets`] logs the line.
///
/// The id is the one the member is named after. `AssetsRequest.Execute`
/// (152–161) has already replaced a zero `FullID` with the key the id was
/// gathered under, so a caller passes the repaired id.
pub fn asset_member_path(id: Uuid, type_code: i8) -> (String, bool) {
    match extension_for(type_code) {
        Some(extension) => (format!("assets/{id}{extension}"), true),
        None => (format!("assets/{id}"), false),
    }
}

/// The id an `assets/` member path names, which is the first 36 units after
/// `ArchiveConstants.ASSETS_PATH` and the extension that follows them.
///
/// [`save::member_plan`] builds every `assets/` path from a [`Uuid`] through
/// [`asset_member_path`], so the text is always the id's own hyphenated form
/// and `None` means a path that did not come from there. The read side parses
/// the same shape out of an archive with a looser rule
/// (`oar::assets::classify`, `UUID.TryParse` over the text before the last
/// `_`); this is the write side's inverse of its own naming, not a reader.
pub fn asset_member_id(path: &str) -> Option<Uuid> {
    let name = path.strip_prefix(super::save::ASSETS_PATH)?;
    // `get` and not a slice: byte 36 of a member name is not a character
    // boundary when a multi-byte one straddles it, and a slice there panics on
    // input this function is public to receive. The pin's counterpart reads the
    // name through `UUID.TryParse`, which answers false for any name whose
    // first 36 characters are not the hex-and-hyphen spelling; `None` here is
    // that false, boundary or not.
    let head = name.get(..36)?;
    Uuid::parse_str(head).ok()
}

/// One asset the gatherer's `GetAsset` (UuidGatherer.cs 775–778) and
/// `AssetsRequest.Execute` (AssetsRequest.cs 140) answer: the two `AssetBase`
/// fields both read, `Type` and `Data`.
#[derive(Clone, Debug)]
pub struct AssetData {
    /// `AssetBase.Type`.
    pub type_code: i8,
    /// `AssetBase.Data`. An asset the service answers with none is `None` from
    /// the source, not an empty vector here: `GetAssetUuids` (586–592) counts
    /// empty data as an error, while `Execute` (146–150) records a null asset
    /// as not found, and the two are different records.
    pub data: Vec<u8>,
}

/// What the **gather** of one save's asset pass recorded.
///
/// The pin keeps these in `UuidGatherer`: `GatheredUuids`, `FailedUUIDs` and
/// its three counters (233–238). What the **fetch** recorded is
/// [`AssetWrite`], a separate record [`request_assets`] produces, and it is
/// deliberately not duplicated here. An earlier shape of this struct carried
/// the fetch's four fields as well — `m_foundAssetUuids`,
/// `m_notFoundAssetUuids`, `AssetsArchiver.m_assetsWritten` and the
/// unrecognized-type record — and [`UuidGatherer::report`], the only place the
/// struct is built, could fill all four empty because the gatherer has fetched
/// nothing; nothing in the crate read them, and a caller outside it reading
/// `report().found` was told zero assets were written by a struct whose own
/// doc named them the pin's. The citations now live on the fields that carry
/// the values.
#[derive(Clone, Debug, Default)]
pub struct AssetReport {
    /// `GatheredUuids`, in the order the pin's dictionary enumerates an
    /// add-only one: first insertion, and a re-assignment replaces the type in
    /// place. [`request_assets`] plans the members in this order.
    pub gathered: Vec<(Uuid, i8)>,
    /// `FailedUUIDs`, in the order they were added. The pin's is a
    /// `HashSet<UUID>` whose order nothing reads — `GatherAll`'s report of it
    /// (509–521) runs only for its `report` argument, which
    /// `ArchiveOneRegion` never passes — so this order is Ferroan's.
    pub failed: Vec<Uuid>,
    /// `UuidGatherer.ErrorCount`.
    pub error_count: u64,
    /// `UuidGatherer.possibleNotAssetCount`.
    pub possible_not_asset_count: u64,
    /// `UuidGatherer.AssetGetCount`: the assets the gatherer fetched.
    pub asset_get_count: u64,
}

impl AssetReport {
    /// The gathered ids, in gather order.
    pub fn gathered_ids(&self) -> Vec<Uuid> {
        self.gathered.iter().map(|(id, _)| *id).collect()
    }
}

/// `UuidGatherer` (49).
#[derive(Debug)]
pub struct UuidGatherer {
    /// `GatheredUuids`, as an ordered vector plus the position of each id.
    gathered: Vec<(Uuid, i8)>,
    index: HashMap<Uuid, usize>,
    /// `FailedUUIDs` (234), as a set and in insertion order.
    failed: HashSet<Uuid>,
    failed_order: Vec<Uuid>,
    /// `UncertainAssetsUUIDs` (235).
    uncertain: HashSet<Uuid>,
    /// `m_assetUuidsToInspect` (255).
    queue: VecDeque<Uuid>,
    /// The queue's own membership, which `Queue<UUID>.Contains` (311, 343)
    /// answers by scanning; a set answers the same question in one step and
    /// the two agree because every enqueue and every dequeue goes through here.
    queued: HashSet<Uuid>,
    skip: HashSet<Uuid>,
    error_count: u64,
    possible_not_asset_count: u64,
    asset_get_count: u64,
}

impl Default for UuidGatherer {
    fn default() -> Self {
        Self::new()
    }
}

impl UuidGatherer {
    /// `new UuidGatherer(assetService)` (264–265): a blank collector and two
    /// empty sets. The asset service is the source [`gather_all`] is given,
    /// because the gatherer itself holds no service.
    pub fn new() -> Self {
        Self {
            gathered: Vec::new(),
            index: HashMap::new(),
            failed: HashSet::new(),
            failed_order: Vec::new(),
            uncertain: HashSet::new(),
            queue: VecDeque::new(),
            queued: HashSet::new(),
            skip: skip_set(),
            error_count: 0,
            possible_not_asset_count: 0,
            asset_get_count: 0,
        }
    }

    /// `Complete` (227): is there nothing left to inspect?
    pub fn complete(&self) -> bool {
        self.queue.is_empty()
    }

    /// `ErrorCount` (237).
    pub fn error_count(&self) -> u64 {
        self.error_count
    }

    /// `possibleNotAssetCount` (236).
    pub fn possible_not_asset_count(&self) -> u64 {
        self.possible_not_asset_count
    }

    /// `AssetGetCount` (238).
    pub fn asset_get_count(&self) -> u64 {
        self.asset_get_count
    }

    /// `GatheredUuids` (233), in gather order.
    pub fn gathered(&self) -> &[(Uuid, i8)] {
        &self.gathered
    }

    /// The gather's `FailedUUIDs.Count`. The `HashSet` is the one
    /// `ArchiveWriteRequest.Save` creates (175), hands to the gatherer's
    /// constructor (181, 253) and `UuidGatherer` holds as `FailedUUIDs` (286);
    /// the pin reads its count at 509 and 512. `Save` passes it to
    /// `AssetsRequest` as `previousErrorsCount` (192), which `Execute` adds to
    /// its own not-found count for the closing line (186, 193–194) — so a
    /// caller that hands [`request_assets`] zero under-reports that line
    /// whenever the gather failed an id.
    pub fn failed_count(&self) -> usize {
        self.failed.len()
    }

    /// What the gather recorded. [`request_assets`] takes the `gathered` list
    /// rather than this struct, and the fetch's own counts land in
    /// [`AssetWrite`]; every field here is one the gatherer holds.
    pub fn report(&self) -> AssetReport {
        AssetReport {
            gathered: self.gathered.clone(),
            failed: self.failed_order.clone(),
            error_count: self.error_count,
            possible_not_asset_count: self.possible_not_asset_count,
            asset_get_count: self.asset_get_count,
        }
    }

    /// `GatheredUuids.ContainsKey` (309, 341, 552, 658).
    fn contains_gathered(&self, id: Uuid) -> bool {
        self.index.contains_key(&id)
    }

    /// The `oar.save-asset-members` budget: the ids the gatherer holds across
    /// the sets that hold them. An id can sit in two sets at once — the
    /// embedded scans mark it uncertain and queue it — so the sum overcounts,
    /// and the cap it is checked against is a capacity rather than a count of
    /// members; `check_plan` counts the members themselves.
    fn held_ids(&self) -> usize {
        self.index.len() + self.queued.len() + self.failed.len() + self.uncertain.len()
    }

    /// Whether the gatherer already holds the id outside the gathered list.
    fn held_elsewhere(&self, id: &Uuid) -> bool {
        self.queued.contains(id) || self.failed.contains(id) || self.uncertain.contains(id)
    }

    /// `GatheredUuids[uuid] = type`, under the `oar.save-asset-members` gate:
    /// a new id enters the list only while the gatherer holds fewer than the
    /// cap's worth of ids, so the ids one asset's bytes name cannot grow it
    /// without bound. An id the gatherer already holds elsewhere is counted
    /// against the cap and the pin's assignment happens for it regardless; a
    /// refused new id reports through `ferroan_diag` and is dropped, and the
    /// pin caps nothing (`GatheredUuids` is a `Dictionary` with no ceiling,
    /// 233).
    fn record(&mut self, id: Uuid, type_code: i8) -> bool {
        match self.index.get(&id).copied() {
            Some(at) => {
                self.gathered[at].1 = type_code;
                true
            }
            None => {
                if !self.held_elsewhere(&id) && self.held_ids() >= MAX_SAVE_ASSET_MEMBERS as usize {
                    refuse(
                        OAR_SAVE_ASSET_MEMBERS,
                        Kind::Hard,
                        MAX_SAVE_ASSET_MEMBERS,
                        self.held_ids() as u64,
                        OAR_ROUTE,
                    );
                    return false;
                }
                self.index.insert(id, self.gathered.len());
                self.gathered.push((id, type_code));
                true
            }
        }
    }

    /// `FailedUUIDs.Add` (565, 572, 590, 640), keeping the insertion order.
    fn mark_failed(&mut self, id: Uuid) {
        if self.failed.insert(id) {
            self.failed_order.push(id);
        }
    }

    /// The `FailedUUIDs` branch shared by `AddGathered` (301–308),
    /// `AddForInspection(uuid)` (333–340), `AddForInspection(uuid, type)`
    /// (650–657) and `GetAssetUuids` (543–550): an id `UncertainAssetsUUIDs`
    /// also holds counts as a possible non-asset, and any other counts as an
    /// error. All four answer `false` and record nothing else.
    fn note_failed(&mut self, id: Uuid) -> bool {
        if self.uncertain.contains(&id) {
            self.possible_not_asset_count += 1;
        } else {
            self.error_count += 1;
        }
        false
    }

    /// `AddGathered(uuid, type)` (293–318).
    pub fn add_gathered(&mut self, id: Uuid, type_code: i8) -> bool {
        if id.is_nil() {
            return false;
        }
        if self.skip.contains(&id) {
            return false;
        }
        if self.failed.contains(&id) {
            return self.note_failed(id);
        }
        if self.contains_gathered(id) {
            return false;
        }
        if self.queued.contains(&id) {
            return false;
        }
        self.record(id, type_code)
    }

    /// The direct `GatheredUuids[uuid] = type` assignment `ArchiveOneRegion`
    /// makes around the gatherer (`ArchiveWriteRequest.cs` 303, 337) and the
    /// object walk makes inside it (`UuidGatherer.cs` 400, 426, 430, 438,
    /// 462, 677, 699, 743, 752): no zero, skip-list or failed check — the
    /// dictionary write consults none of them — an id the gather holds keeps
    /// its place and takes the new type, and a new id is appended under the
    /// `oar.save-asset-members` gate [`record`] enforces.
    ///
    /// [`UuidGatherer::add_gathered`] is the other write, `AddGathered`
    /// (293–318), which refuses all three and this one does not; the pin uses
    /// each where it uses it, and [`gather_region_assets`] follows it.
    pub fn set_gathered(&mut self, id: Uuid, type_code: i8) -> bool {
        self.record(id, type_code)
    }

    /// `AddForInspection(uuid)` (325–350): queue the id for inspection.
    pub fn add_for_inspection(&mut self, id: Uuid) -> bool {
        if id.is_nil() {
            return false;
        }
        if self.skip.contains(&id) {
            return false;
        }
        if self.failed.contains(&id) {
            return self.note_failed(id);
        }
        if self.contains_gathered(id) {
            return false;
        }
        if self.queued.contains(&id) {
            return false;
        }
        // The `oar.save-asset-members` gate: a new id is queued while the
        // gatherer holds fewer than the cap's worth. An id the embedded
        // scans' uncertain mark already holds is counted against the cap, so
        // the mark reads as the admission it is and this does not report a
        // second refusal for it.
        if !self.uncertain.contains(&id) && self.held_ids() >= MAX_SAVE_ASSET_MEMBERS as usize {
            refuse(
                OAR_SAVE_ASSET_MEMBERS,
                Kind::Hard,
                MAX_SAVE_ASSET_MEMBERS,
                self.held_ids() as u64,
                OAR_ROUTE,
            );
            return false;
        }
        self.queue.push_back(id);
        self.queued.insert(id);
        true
    }

    /// The embedded scans' mark and queue call (804–805), under the
    /// `oar.save-asset-members` gate. The pin marks the parsed id uncertain
    /// before it queues it, and the mark is what makes a rediscovered failed
    /// id count as a possible non-asset rather than an error, so an id the
    /// gatherer already holds keeps both calls. A gathered id's mark reads
    /// nowhere — `note_failed` sees the uncertain set only for a failed id,
    /// and no path fails one that is gathered — and its queue call the pin's
    /// own checks answer with nothing, so the scan skips both rather than let
    /// a walk over already-gathered ids grow the mark set without bound. A
    /// `ToSkip` id is one of the pin's fixed literals and its mark is bounded
    /// the same way. A new id passes the cap check here, and the queue call
    /// reads the mark it just made as its own admission, so one refusal
    /// reports once and leaves nothing behind.
    fn mark_uncertain_and_queue(&mut self, id: Uuid) {
        if self.index.contains_key(&id) {
            return;
        }
        if !self.skip.contains(&id)
            && !self.held_elsewhere(&id)
            && self.held_ids() >= MAX_SAVE_ASSET_MEMBERS as usize
        {
            refuse(
                OAR_SAVE_ASSET_MEMBERS,
                Kind::Hard,
                MAX_SAVE_ASSET_MEMBERS,
                self.held_ids() as u64,
                OAR_ROUTE,
            );
            return;
        }
        self.uncertain.insert(id);
        self.add_for_inspection(id);
    }

    /// `AddForInspection(uuid, type)` (644–687): collect the uuids which
    /// require further asset fetches, and mark the others as gathered.
    ///
    /// The nine types the `switch` (662–679) queues are the ones whose data
    /// can name another asset; every other type is recorded with the type it
    /// was reached as. The pin's `catch` (681–686) logs and rethrows, and
    /// nothing inside the `try` can throw: both branches are a set lookup and
    /// a dictionary assignment, so there is no rethrow to port.
    pub fn add_for_inspection_typed(&mut self, id: Uuid, type_code: i8) {
        if id.is_nil() {
            return;
        }
        if self.failed.contains(&id) {
            self.note_failed(id);
            return;
        }
        if self.contains_gathered(id) {
            return;
        }
        match type_code {
            BODYPART | CLOTHING | GESTURE | NOTECARD | LSL_TEXT | OS_MATERIAL | OBJECT
            | SETTINGS | MATERIAL => {
                self.add_for_inspection(id);
            }
            _ => {
                self.record(id, type_code);
            }
        }
    }

    /// `AddForInspection(sceneObject)` (361–476): every asset id one scene
    /// object reaches.
    ///
    /// The pin's first line is `if (sceneObject.IsDeleted) return` (365–366).
    /// Ferroan's caller has already applied [`crate::oar::save_bodies::archivable`],
    /// which omits a deleted group along with an attached, temporary and
    /// in-transit one (`ArchiveOneRegion` 232), so a group reaching here is
    /// not deleted and the test is the caller's.
    ///
    /// Each part's own `try`/`catch` (376, 469–472) logs and continues with
    /// the next part. Ferroan's readers answer an error instead of throwing —
    /// a texture entry that does not parse becomes the zero entry
    /// (`prim_appearance::parsed_entry`), and an extra-parameter block that
    /// does not decode answers no ids — so there is no per-part catch to
    /// port, and a part whose bytes are wrong contributes what its readable
    /// fields contribute.
    pub fn add_for_scene_object(&mut self, group: &ObjectGroup) {
        for part in &group.parts {
            self.add_for_part(part);
        }
    }

    /// One part of `AddForInspection(sceneObject)` (368–473).
    fn add_for_part(&mut self, part: &ObjectPart) {
        // `part.Shape.Textures` (378–397). `Shape.Textures` answers a
        // `TextureEntry` and never null, so the pin's two null tests are the
        // entry's own default face and face array; Ferroan's parsed entry
        // answers `None` for a default face decoded from fewer than 16 bytes
        // and `None` for a face slot the bytes left out.
        let entry = parsed_entry(&part.shape.texture);
        if let Some(default) = entry.default_view() {
            self.record_texture_entry_ids(&default);
        }
        let mut sides = i64::from(number_of_sides(&part.shape));
        for index in 0..ferroan_types::MAX_FACES {
            let Some(face) = entry.face_view(index) else {
                // `if (texture is not null)` (391): a null face is skipped,
                // and the `--nsides` below still runs, as the pin's does.
                sides -= 1;
                if sides <= 0 {
                    break;
                }
                continue;
            };
            self.record_texture_entry_ids(&face);
            sides -= 1;
            if sides <= 0 {
                break;
            }
        }

        // `part.Shape.SculptTexture` and `ProjectionTextureUUID` (399–403).
        let (sculpt, projection) = xml::shape_texture_ids(&part.shape.extra_params);
        if !sculpt.is_nil() {
            self.record(sculpt, TEXTURE);
        }
        if !projection.is_nil() {
            self.record(projection, TEXTURE);
        }

        // `part.Shape.RenderMaterials` (405–423). The pin reads `entries` off
        // the shape's render-materials object, which `PrimitiveBaseShape`
        // builds from the `0x80` MaterialsEP block of `ExtraParams`, and
        // `overrides` off the materials object the `MatOvrd` column parses
        // into; [`xml::material_entries`] and [`ObjectPart::shape`]'s
        // `materials` are those two.
        for (_face, material) in xml::material_entries(&part.shape.extra_params) {
            if !material.is_nil() {
                self.add_for_inspection_typed(material, MATERIAL);
            }
        }
        if let Some(overrides) = part
            .shape
            .materials
            .as_ref()
            .and_then(|materials| materials.overrides.as_ref())
        {
            for override_ in overrides {
                if !override_.data.is_empty() {
                    self.record_embedded_asset_data_text(&override_.data);
                }
            }
        }

        // `part.CollisionSound` (424–426). The pin also skips its own
        // `invalidCollisionSoundUUID`, `ffffffff-ffff-ffff-ffff-ffffffffffff`
        // (SceneObjectPart.cs 1666), which `ToSkip` already holds, so the
        // second test never refuses an id the first would not.
        if !part.collision_sound.is_nil() && part.collision_sound != INVALID_COLLISION_SOUND {
            self.record(part.collision_sound, SOUND);
        }

        // `part.Sound` (428–430).
        if !part.sound.is_nil() {
            self.record(part.sound, SOUND);
        }

        // `part.ParticleSystem` (432–446) is not ported: Ferroan's
        // `particles.rs` has no reader for a system's bytes. Recorded in
        // found/Q679.md.

        // `part.TaskInventory.GetItems()` (448–454). `TaskInventoryItem.Type`
        // is the asset type (TaskInventoryItem.cs 105), which Ferroan keeps as
        // `asset_type`; the pin's `(sbyte)` cast is the low byte.
        for item in &part.items {
            self.add_for_inspection_typed(item.asset_id, item.asset_type as i8);
        }

        // `part.Animations` (456–465). The pin iterates a
        // `Dictionary<UUID, ObjectAnimation>`'s keys; Ferroan keeps the
        // animations in a vector, whose order is the one the pin's insertion
        // order would be for a part loaded in stored order.
        if let Some(animations) = part.animations.as_ref() {
            for animation in animations {
                if !animation.id.is_nil()
                    && !self.skip.contains(&animation.id)
                    && !self.failed.contains(&animation.id)
                {
                    self.record(animation.id, ANIMATION);
                }
            }
        }

        // `RecordMaterialsUuids(part)` (467).
        self.record_materials_uuids(part);
    }

    /// `RecordTextureEntryAssetUuids` (692–704): one face's texture and its
    /// material.
    ///
    /// The texture is skipped when it is zero, when `ToSkip` holds it or when
    /// `FailedUUIDs` does — the pin tests `FailedUUIDs` here without counting
    /// an error, unlike the four methods above. The material goes to
    /// `AddForInspection(uuid)`, the untyped overload (703), so it is
    /// fetched and dispatched on the type the asset service answers.
    fn record_texture_entry_ids(&mut self, face: &ferroan_types::TextureFaceView) {
        if !face.texture_id.is_nil()
            && !self.skip.contains(&face.texture_id)
            && !self.failed.contains(&face.texture_id)
        {
            self.record(face.texture_id, TEXTURE);
        }
        if !face.material_id.is_nil() {
            self.add_for_inspection(face.material_id);
        }
    }

    /// `RecordMaterialsUuids` (711–766): the normal and specular maps a part's
    /// `DynAttrs` carry as legacy materials.
    ///
    /// The pin's read is two steps and three levels. `TryGetStore("OpenSim",
    /// "Materials", out materialsStore)` (719) is the namespace map's `Materials`
    /// *store* — `DAMap.TryGetStore` (`DAMap.cs` 275–294) and its `SetStore`
    /// counterpart (230–248) index `m_map[namespace][storeName]`, and
    /// `MaterialsModule.GetLegacyStoredMaterialsInPart` (`MaterialsModule.cs`
    /// 282 and 286) reaches the same store the same way — and only then does
    /// `materialsStore.TryGetValue("Materials", out osdMaterials)` (725) take the
    /// store's own `Materials` key, which is the array (727). The walk then
    /// reads each element's `Material` map for `NormMap` and `SpecMap`, each
    /// inside its own `try`/`catch` that logs a warning and moves to the next
    /// element (733, 759–762).
    ///
    /// Ferroan's `DynAttrs` is the parsed LLSD and keeps that shape level for
    /// level: `dyn_attrs_from_llsd` (`crates/ferroan-scene/src/payloads.rs`
    /// 315–326) retains a namespace value that is a map and, inside each
    /// namespace, a store value that is a map, so a parsed part is
    /// `namespaces["OpenSim"] = Map { "Materials": Map { "Materials":
    /// Array[..] } }` — the namespace map, then the store map, then the array.
    /// Reading the namespace map as the store, as this function did before the
    /// review round of 16 December, finds the store map where it wants the
    /// array and gathers nothing. A value of the wrong shape is a missing key
    /// rather than the pin's throw, and the walk answers nothing for it; the
    /// `lock` (717) has no counterpart because the frame thread is the only
    /// writer.
    fn record_materials_uuids(&mut self, part: &ObjectPart) {
        let Some(dyn_attrs) = part.dyn_attrs.as_ref() else {
            return;
        };
        let Some(ferroan_llsd::Llsd::Map(namespace)) = dyn_attrs.namespaces.get("OpenSim") else {
            return;
        };
        let Some(ferroan_llsd::Llsd::Map(store)) = namespace.get("Materials") else {
            return;
        };
        let Some(ferroan_llsd::Llsd::Array(materials)) = store.get("Materials") else {
            return;
        };
        for element in materials {
            let ferroan_llsd::Llsd::Map(entry) = element else {
                continue;
            };
            let Some(ferroan_llsd::Llsd::Map(material)) = entry.get("Material") else {
                continue;
            };
            for key in ["NormMap", "SpecMap"] {
                if let Some(id) = material.get(key).and_then(as_uuid)
                    && !id.is_nil()
                {
                    self.record(id, TEXTURE);
                }
            }
        }
    }

    /// `GatherNext` (482–494): inspect the next queued id.
    pub fn gather_next<F>(&mut self, source: &mut F) -> bool
    where
        F: FnMut(Uuid) -> Option<AssetData>,
    {
        self.gather_next_at_cap(source, MAX_SAVE_MEMBER_BYTES)
    }

    /// [`gather_next`]'s one-id step, with the `oar.save-member-bytes` figure
    /// one fetched body is bounded against as a parameter.
    ///
    /// Production passes [`MAX_SAVE_MEMBER_BYTES`] and nothing else reaches
    /// this. The figure is a parameter for the same reason
    /// [`super::save::save_oar_at_cap`]'s is: it is 1536 MiB and no test
    /// allocates one, and the test that drives the gather loop past a
    /// reachable cap — the loop [`gather_all`] runs, and not a copy of it —
    /// needs a cap it can reach. A test that reddens in that loop reddens on
    /// the production path: `a_gather_past_the_cap_is_refused_by_the_loop`.
    fn gather_next_at_cap<F>(&mut self, source: &mut F, body_cap: u64) -> bool
    where
        F: FnMut(Uuid) -> Option<AssetData>,
    {
        if self.complete() {
            return false;
        }
        let Some(next) = self.queue.pop_front() else {
            return false;
        };
        self.queued.remove(&next);
        self.get_asset_uuids(next, source, body_cap);
        !self.queue.is_empty()
    }

    /// `GatherAll` (500–524), with the pin's `report` argument left false as
    /// `ArchiveOneRegion` leaves it (264, 280): the `FailedUUIDs` listing at
    /// 509–521 is not written.
    pub fn gather_all<F>(&mut self, source: &mut F)
    where
        F: FnMut(Uuid) -> Option<AssetData>,
    {
        self.gather_all_at_cap(source, MAX_SAVE_MEMBER_BYTES)
    }

    /// [`gather_all`]'s drain loop, with the per-body cap as a parameter, for
    /// the reason [`gather_next_at_cap`]'s is: production passes
    /// [`MAX_SAVE_MEMBER_BYTES`] and nothing else reaches this, and the test
    /// that drives the real loop past a reachable cap drives this one.
    fn gather_all_at_cap<F>(&mut self, source: &mut F, body_cap: u64)
    where
        F: FnMut(Uuid) -> Option<AssetData>,
    {
        if self.complete() {
            return;
        }
        while self.gather_next_at_cap(source, body_cap) {}
    }

    /// `GetAssetUuids` (538–642): fetch one id and gather what its data names.
    ///
    /// `body_cap` is the `oar.save-member-bytes` figure one fetched body is
    /// bounded against before it is scanned or decoded. [`gather_next_at_cap`]
    /// threads it to every fetch and [`gather_next`] reaches it with
    /// [`MAX_SAVE_MEMBER_BYTES`]; the figure is a parameter because it is
    /// 1536 MiB and no test allocates one, the shape `save_oar_at_cap` and
    /// `request_assets_at_cap` take, and `a_gather_past_the_cap_is_refused_by_the_loop`
    /// drives the loop past a reachable cap.
    fn get_asset_uuids<F>(&mut self, id: Uuid, source: &mut F, body_cap: u64)
    where
        F: FnMut(Uuid) -> Option<AssetData>,
    {
        if id.is_nil() {
            return;
        }
        if self.failed.contains(&id) {
            self.note_failed(id);
            return;
        }
        if self.contains_gathered(id) {
            return;
        }

        // `GetAsset` (558) inside the pin's `try`/`catch` (556–567). A source
        // that answers `None` is the pin's null asset (569–578); a source that
        // fails is Ferroan's own error and is recorded the way the pin records
        // a throw, which is the same record: an error count and `FailedUUIDs`.
        let asset = source(id);
        let Some(asset) = asset else {
            self.mark_failed(id);
            if self.uncertain.contains(&id) {
                self.possible_not_asset_count += 1;
            } else {
                self.error_count += 1;
            }
            return;
        };

        self.asset_get_count += 1;
        self.uncertain.remove(&id);

        if asset.data.is_empty() {
            self.error_count += 1;
            self.mark_failed(id);
            return;
        }

        // `oar.save-member-bytes` at the gather, the one bound between the
        // fetch and the scanners. The pin scans every body it fetches and caps
        // nothing, but the gather fetches up to `oar.save-asset-members` bodies
        // and only the ids that become members are ever charged: the bytes a
        // fetched body carries are read and — for an object's base64 elements,
        // through `NodeCursor::xml_binary` — decoded into a fresh `Vec` of up
        // to three quarters of the body, with no bound in front of them. A body
        // over the cap is refused here: the id is not gathered, counted as an
        // error and failed the way the pin's empty data (586–592) is, the
        // refusal reports, and the gather goes on with the rest. The write
        // would refuse the same body anyway (`check_body`), so refusing it here
        // saves the scan and the second fetch with it.
        let body_len = asset.data.len() as u64;
        if body_len > body_cap {
            refuse(
                OAR_SAVE_MEMBER_BYTES,
                Kind::Hard,
                body_cap,
                body_len,
                OAR_ROUTE,
            );
            self.error_count += 1;
            self.mark_failed(id);
            return;
        }

        self.record(id, asset.type_code);

        // `if (assetBase.Data.Length < 36) return` (597–598).
        if asset.data.len() < 36 {
            return;
        }

        // The pin wraps this `switch` in a `try`/`catch` (600, 634–641) that
        // logs, removes the id from `GatheredUuids`, counts an error and adds
        // it to `FailedUUIDs`. No scanner below can throw: every reader answers
        // an error or a missing key instead, a base64 body that does not decode
        // is `None` (the pin's `TryGetXMLBinary` catch, 1006–1013) and a
        // malformed XML document ends the node walk (937–938, 947–950) rather
        // than raising. The catch therefore has nothing to catch here, and with
        // it the removal at 638.

        match asset.type_code {
            BODYPART | CLOTHING => {
                // `RecordWearableAssetUuids` (604–607) is not ported: it reads
                // through `osUTF8Slice`. Recorded in found/Q679.md.
            }
            GESTURE => {
                // `RecordGestureAssetUuids` (608–610) is not ported, for the
                // same reason.
            }
            NOTECARD => {
                // `RecordNoteCardEmbeddedAssetUuids` (611–613) is not ported:
                // `SLUtil.GetEmbeddedAssetIDs` needs `getField`, `deMoronize`
                // and `Util.GetUUIDsOnString`. Recorded in found/Q679.md.
            }
            LSL_TEXT | SETTINGS | MATERIAL => self.record_embedded_asset_data(&asset.data),
            OS_MATERIAL => self.record_material_asset_uuids(&asset.data),
            OBJECT => self.record_scene_object_asset_uuids(&asset.data),
            _ => {}
        }
    }

    /// `RecordEmbeddedAssetDataUuids(AssetBase)` (785–788), which hands the
    /// asset's bytes to the `osUTF8` overload (790–815).
    ///
    /// The byte form scans from index 8 for a `-`, reads the 36 units ending
    /// two before it as a UUID, and on a parse steps 37 units on and queues
    /// the id as uncertain; on a failed parse it steps 9. Its `Length < 36`
    /// guard is commented out in the pin (792–793), so a short buffer scans
    /// nothing rather than returning, which the loop bound already gives.
    fn record_embedded_asset_data(&mut self, data: &[u8]) {
        let total = data.len() as i64;
        let mut index: i64 = 8;
        while index < total - 28 {
            let at = index as usize;
            if data[at] != b'-' {
                index += 1;
                continue;
            }
            let start = at - 8;
            let end = (start + 36).min(data.len());
            let slice = &data[start..end];
            match std::str::from_utf8(slice)
                .ok()
                .and_then(ferroan_llsd::parse_uuid_str)
            {
                Some(id) => {
                    if !id.is_nil() {
                        self.mark_uncertain_and_queue(id);
                    }
                    index += 37;
                }
                None => index += 9,
            }
        }
    }

    /// `RecordEmbeddedAssetDataUuids(ReadOnlySpan<char>)` (817–842), the form
    /// `AddForInspection(sceneObject)` reaches with a material override's text
    /// (419–420).
    ///
    /// This overload does carry the pin's `Length < 36` guard (819–820), which
    /// counts UTF-16 units as the span does, and parses with `UUID.TryParse`,
    /// which [`ferroan_llsd::parse_uuid_str`] is. The window at 827 is 36 units
    /// of that span, so the units are counted here and not in bytes: a
    /// multi-byte character moves the pin's scan and moves this one with it.
    fn record_embedded_asset_data_text(&mut self, text: &str) {
        let units: Vec<u16> = text.encode_utf16().collect();
        let total = units.len() as i64;
        if total < 36 {
            return;
        }
        let mut index: i64 = 8;
        while index < total - 28 {
            if units[index as usize] != u16::from(b'-') {
                index += 1;
                continue;
            }
            let from = (index - 8) as usize;
            let to = (from + 36).min(units.len());
            let window = String::from_utf16_lossy(&units[from..to]);
            match ferroan_llsd::parse_uuid_str(&window) {
                Some(id) => {
                    if !id.is_nil() {
                        self.mark_uncertain_and_queue(id);
                    }
                    index += 37;
                }
                None => index += 9,
            }
        }
    }

    /// `RecordMaterialAssetUuids` (1289–1309): the texture ids a material
    /// asset's `<uuid>` elements name.
    fn record_material_asset_uuids(&mut self, data: &[u8]) {
        let mut cursor = NodeCursor { data, at: 0 };
        while let Some(header) = cursor.next_node() {
            if header.starts_with('/') {
                continue;
            }
            if !header.starts_with("uuid") {
                continue;
            }
            if header.ends_with('/') {
                continue;
            }
            let Some(text) = cursor.take_until(b'<') else {
                continue;
            };
            if let Some(id) = ferroan_llsd::parse_uuid_str(text.trim())
                && !id.is_nil()
            {
                self.record(id, TEXTURE);
            }
        }
    }

    /// `RecordSceneObjectAssetUuids` (1039–1224): the asset ids a stored
    /// object asset's XML names, which is how a nested object's textures and
    /// the items it carries are reached.
    ///
    /// Two branches are not ported and are recorded in found/Q679.md:
    /// `ParticleSystem` (1145–1166), which needs the pin's
    /// `Primitive.ParticleSystem(byte[], int)` reader, and the notecard scan,
    /// which this method does not reach.
    fn record_scene_object_asset_uuids(&mut self, data: &[u8]) {
        let mut cursor = NodeCursor { data, at: 0 };
        while let Some(node) = cursor.next_node() {
            if node.starts_with('/') {
                continue;
            }
            if node.starts_with("SOPAnims") {
                if node.ends_with('/') {
                    continue;
                }
                if let Some(bytes) = cursor.xml_binary()
                    && bytes.len() > 16
                {
                    self.record_sop_anims(&bytes);
                }
            } else if node.starts_with("CollisionSound") {
                // `if (!nodeName.EndsWith('d')) continue` (1082–1083): only
                // the opening `<CollisionSound` counts, not a closing tag.
                if !node.ends_with('d') {
                    continue;
                }
                if let Some(id) = cursor.xml_uuid_value()
                    && !id.is_nil()
                {
                    self.record(id, SOUND);
                }
            } else if node.starts_with("SoundID") {
                if node.ends_with('/') {
                    continue;
                }
                if let Some(id) = cursor.xml_uuid_value()
                    && !id.is_nil()
                {
                    self.record(id, SOUND);
                }
            } else if node.starts_with("SculptTexture") {
                if node.ends_with('/') {
                    continue;
                }
                if let Some(id) = cursor.xml_uuid_value()
                    && !id.is_nil()
                {
                    self.record(id, TEXTURE);
                }
            } else if node.starts_with("ExtraParams") {
                if node.ends_with('/') {
                    continue;
                }
                if let Some(bytes) = cursor.xml_binary()
                    && bytes.len() > 16
                {
                    self.record_extra_params(&bytes);
                }
            } else if node.starts_with("ParticleSystem") {
                // Not ported (1145–1166): no byte reader in Ferroan.
                continue;
            } else if node.starts_with("TextureEntry") {
                if node.ends_with('/') {
                    continue;
                }
                if let Some(bytes) = cursor.xml_binary()
                    && bytes.len() > 16
                {
                    self.record_texture_entry_bytes(&bytes);
                }
            } else if node.starts_with("TaskInventory") {
                if node.ends_with('/') {
                    continue;
                }
                self.record_task_inventory(&mut cursor);
            } else if node.starts_with("MatOvrd") {
                if node.ends_with('/') {
                    continue;
                }
                if let Some(bytes) = cursor.xml_binary()
                    && bytes.len() > 36
                {
                    self.record_embedded_asset_data(&bytes);
                }
            }
        }
    }

    /// The `SOPAnims` branch (1047–1079): the animation ids a coalesced
    /// object's blob carries.
    ///
    /// `Utils.BytesToUInt16(abytes, 0)` is the count, little-endian as the
    /// blob is written, and each entry is a 16-byte id followed by a one-byte
    /// name length and that many name bytes. A zero id ends the walk (1063),
    /// as the pin's `break` does, and the pin's whole branch sits inside a
    /// `try`/`catch` that swallows a short blob (1054, 1077), so an entry that
    /// runs past the end stops the walk rather than panicking.
    fn record_sop_anims(&mut self, bytes: &[u8]) {
        let Some(count) = bytes
            .get(..2)
            .map(|pair| u16::from_le_bytes([pair[0], pair[1]]))
        else {
            return;
        };
        let mut position = 2usize;
        for _ in 0..count {
            let Some(id) = bytes.get(position..position + 16).map(Uuid::from_slice) else {
                return;
            };
            // A 16-byte slice is always a valid UUID; the `Err` is the slice
            // the `get` above already refused.
            let Ok(id) = id else {
                // INFALLIBLE: `Uuid::from_slice` answers `Err` only for a
                // slice that is not 16 bytes, and `get` above gave it 16.
                return;
            };
            if id.is_nil() {
                break;
            }
            if !self.skip.contains(&id) && !self.failed.contains(&id) {
                self.record(id, ANIMATION);
            }
            position += 16;
            let Some(length) = bytes.get(position) else {
                return;
            };
            position += 1 + usize::from(*length);
        }
    }

    /// The `ExtraParams` branch (1101–1144): the projection texture and the
    /// render-material entries a stored object's extra parameters name. The
    /// pin's sculpt read in this branch is the commented-out
    /// `/* multiple store ... */` block (1131–1139), so the blob's sculpt
    /// texture — the first id [`xml::shape_texture_ids`] answers — is
    /// gathered nowhere here.
    fn record_extra_params(&mut self, bytes: &[u8]) {
        let (_sculpt, projection) = xml::shape_texture_ids(bytes);
        if !projection.is_nil()
            && !self.skip.contains(&projection)
            && !self.failed.contains(&projection)
        {
            self.record(projection, TEXTURE);
        }
        for (_face, material) in xml::material_entries(bytes) {
            if !material.is_nil() {
                self.add_for_inspection_typed(material, MATERIAL);
            }
        }
    }

    /// The `TextureEntry` branch (1167–1197). Unlike the part's own pass, this
    /// one walks every face the entry holds and applies no side count (1186).
    fn record_texture_entry_bytes(&mut self, bytes: &[u8]) {
        let entry = parsed_entry(bytes);
        if let Some(default) = entry.default_view() {
            self.record_texture_entry_ids(&default);
        }
        for index in 0..ferroan_types::MAX_FACES {
            if let Some(face) = entry.face_view(index) {
                self.record_texture_entry_ids(&face);
            }
        }
    }

    /// The `TaskInventory` branch (1198–1212): the asset ids the items name,
    /// each queued through the untyped `AddForInspection` (1207) so the fetch
    /// answers the type.
    fn record_task_inventory(&mut self, cursor: &mut NodeCursor<'_>) {
        while let Some(node) = cursor.next_node() {
            if node.starts_with("AssetID") {
                if let Some(id) = cursor.xml_uuid_value()
                    && !id.is_nil()
                {
                    self.add_for_inspection(id);
                }
            } else if node.starts_with("/TaskInventory") {
                break;
            }
        }
    }
}

impl GatheredAssets for UuidGatherer {
    /// `Util.AddToGatheredIds` (`Util.cs` 3704–3709): a zero id is skipped and
    /// every other id is written with its type through
    /// [`UuidGatherer::set_gathered`]. The pin's dictionary write consults
    /// neither the skip list nor the failed set, so neither does this — the
    /// default sky frame's bloom id is a `ToSkip` literal and still lands.
    fn add_to_gathered(&mut self, id: Uuid, type_code: i8) {
        if id.is_nil() {
            return;
        }
        self.set_gathered(id, type_code);
    }
}

/// `RegionSettings.DEFAULT_TERRAIN_TEXTURE_1` to `_4`
/// (`RegionSettings.cs` 109–112), the ids a region's `TerrainTexture1` to
/// `_4` hold when nobody set them: the pin's block
/// (`ArchiveWriteRequest.cs` 302–312) gathers a texture only where it differs
/// from these. `the_region_block_defaults_are_the_pins_literals` pins each
/// byte array against the spelling above.
const DEFAULT_TERRAIN_TEXTURES: [Uuid; 4] = [
    uuid::uuid!("b8d3965a-ad78-bf43-699b-bff8eca6c975"),
    uuid::uuid!("abb783e6-3e93-26c0-248a-247666855da3"),
    uuid::uuid!("179cdabd-398a-9b6b-1391-4dc333ba321f"),
    uuid::uuid!("beb169c7-11ea-fff2-efe5-0f24dc881df2"),
];

/// `RegionSettings.DEFAULT_TERRAIN_PBR_1` to `_4` (`RegionSettings.cs`
/// 114–117) — the same four literals as the textures, declared separately
/// because the pin declares them separately, and the block
/// (`ArchiveWriteRequest.cs` 314–324) compares each `TerrainPBR` to its own.
const DEFAULT_TERRAIN_PBRS: [Uuid; 4] = DEFAULT_TERRAIN_TEXTURES;

/// One parcel's two reads of `ArchiveOneRegion`'s parcel loop
/// (`ArchiveWriteRequest.cs` 331–338).
#[derive(Clone, Copy, Debug)]
pub struct ParcelAssets<'a> {
    /// `LandData.Environment`: the parcel's viewer environment, `None` for the
    /// pin's null (`LandData.cs` 754 initializes it null and a parcel that
    /// never loaded one keeps it), which the loop skips.
    pub environment: Option<&'a ViewerEnvironment>,
    /// `LandData.MediaID` (`LandData.cs` 501–514): gathered as a texture when
    /// it is not the zero id, and left alone when it is.
    pub media_id: Uuid,
}

/// The region-side reads `ArchiveOneRegion`'s block
/// (`ArchiveWriteRequest.cs` 299–338) makes of the scene: `RegionInfo`'s
/// `RegionSettings` eight terrain ids, `scene.RegionEnvironment`
/// (`Scene.cs` 2298–2309, null until the environment module assigns it) and
/// every parcel of `scene.LandChannel.AllParcels()` in the channel's order.
///
/// The wiring that drives `save oar` fills this from the region settings row,
/// the environment module and the parcel map; the P5.66 row owns the
/// `settings/` and `landdata/` member bodies these same inputs feed there.
#[derive(Clone, Copy, Debug)]
pub struct RegionAssets<'a> {
    /// `RegionSettings.TerrainTexture1` to `_4`.
    pub terrain_textures: [Uuid; 4],
    /// `RegionSettings.TerrainPBR1` to `_4`.
    pub terrain_pbr: [Uuid; 4],
    /// `scene.RegionEnvironment`, `None` for the scene that holds none.
    pub region_environment: Option<&'a ViewerEnvironment>,
    /// `scene.LandChannel.AllParcels()` in order, each one's `LandData`.
    pub parcels: &'a [ParcelAssets<'a>],
}

/// `ArchiveOneRegion`'s terrain-texture, PBR, environment and parcel-media
/// block, `ArchiveWriteRequest.cs` 299–338 — "Make sure that we also request
/// terrain texture assets" — beside the object walk and in front of `Save`.
///
/// The order is the pin's, because the gathered list is the pin's dictionary
/// and an archive's `assets/` members and a fetch pass follow it:
///
/// 1. each `TerrainTexture` that differs from its default is a direct
///    `assetUuids[id] = Texture` write (302–312) — [`set_gathered`], no zero,
///    skip or failed check, the dictionary write consulting none;
/// 2. each `TerrainPBR` that differs from its default goes through
///    `AddForInspection` (314–324), which refuses an id the direct writes or
///    the object walk already gathered;
/// 3. `assetGatherer.GatherAll()` (326) fetches what the queue holds and
///    records each id with the type the asset service answered — a PBR
///    material's member is named by that type, not by a guess;
/// 4. `scene.RegionEnvironment.GatherAssets` (328–329) writes the region
///    environment's ids, water frames before sky frames, each in its own
///    order, through [`GatheredAssets`];
/// 5. every parcel (331–338): its environment's ids the same way, then its
///    `MediaID` as a texture when it is not the zero id.
///
/// The block is not inside `SaveAssets`: the pin runs it under `--noassets`
/// too, the PBR fetch and the dictionary writes included, and `save_oar` is
/// what drops the members. `gatherer` is the same gatherer the object walk
/// filled — the pin constructs one per region against the shared dictionary
/// (253) — and `source` is the asset service both the inspection fetch and
/// [`request_assets`] read.
pub fn gather_region_assets<F>(
    gatherer: &mut UuidGatherer,
    source: &mut F,
    region: &RegionAssets<'_>,
) where
    F: FnMut(Uuid) -> Option<AssetData>,
{
    for (value, default) in region.terrain_textures.iter().zip(DEFAULT_TERRAIN_TEXTURES) {
        if *value != default {
            gatherer.set_gathered(*value, TEXTURE);
        }
    }
    for (value, default) in region.terrain_pbr.iter().zip(DEFAULT_TERRAIN_PBRS) {
        if *value != default {
            gatherer.add_for_inspection(*value);
        }
    }
    gatherer.gather_all(source);
    if let Some(environment) = region.region_environment {
        environment.gather_assets(gatherer);
    }
    for parcel in region.parcels {
        if let Some(environment) = parcel.environment {
            environment.gather_assets(gatherer);
        }
        if !parcel.media_id.is_nil() {
            gatherer.set_gathered(parcel.media_id, TEXTURE);
        }
    }
}

/// `OSD.AsUUID()` of one dyn-attribute value: a UUID as it is, a string
/// through `UUID.TryParse`, and anything else as nothing, which is the pin's
/// per-element `catch` (759–762) answering no id for that element.
fn as_uuid(value: &ferroan_llsd::Llsd) -> Option<Uuid> {
    match value {
        ferroan_llsd::Llsd::Uuid(id) => Some(*id),
        ferroan_llsd::Llsd::String(text) => ferroan_llsd::parse_uuid_str(text),
        _ => None,
    }
}

/// `getxmlNode` (927–954) and the two readers built on it, over one asset's
/// bytes.
///
/// The pin's two `while` loops each `break` on their first iteration (931–936
/// and 941–946), so each is the `if` it reads as. The first is reproduced: an
/// escaped `<` advances the slice once and the scan goes on past it.
///
/// The second is not, deliberately: the decision is recorded in
/// `D-Q679-the-asset-xml-escape-scan-diverges` under `docs/decisions/`, and the
/// 22-case measurement that splits the two in
/// [docs/found/Q679.md](../../../../docs/found/Q679.md).
/// The pin tests `data[st - 1]` after incrementing
/// `st`, and `st` still names the position in the slice the first loop may have
/// advanced — so on ordinary input it re-tests the `<` it just consumed and the
/// branch never runs, and after an advance it indexes a byte unrelated to `>`.
/// This tests the byte before the `>` it found. The two agree on the node
/// header the pin's own serializer writes — `WriteUUID`
/// (`SceneObjectSerializer.cs` 1843–1851) nests `<UUID>` directly inside
/// `CollisionSound`, `SoundID`, `SculptTexture` and the task inventory's
/// `AssetID`, with no text and no escape between — and they part on a `>` in
/// the text before the next `<`, and on a backslash before the header's `<` or
/// `>`. Which the pin answers on those needs `osUTF8Slice`'s own source, which
/// is not in the pin's tree (`docs/tranquillity-bugs/tb343-the-scan-runs-for.md`
/// names libopenmetaverse at `a3596616c1c8cf23d2cfb9c71e0b0b4dd36d7d6b` as the
/// only place), so the scan stays the readable one and the parting is recorded
/// rather than reproduced from an index the pin does not explain.
struct NodeCursor<'a> {
    data: &'a [u8],
    at: usize,
}

impl<'a> NodeCursor<'a> {
    fn index_of(&self, byte: u8, from: usize) -> Option<usize> {
        (from..self.data.len()).find(|&at| self.data[at] == byte)
    }

    /// `getxmlNode` (927–954): the next node's header, and the cursor left
    /// just past its `>`. `None` is the pin's `-1`, which ends both callers'
    /// loops.
    fn next_node(&mut self) -> Option<&'a str> {
        let mut st = self.index_of(b'<', self.at)?;
        if st > 0 && self.data[st - 1] == b'\\' {
            self.at = st + 1;
        }
        st += 1;
        let mut ed = self.index_of(b'>', st)?;
        if ed > 0 && self.data[ed - 1] == b'\\' {
            self.at = ed + 1;
            ed = self.index_of(b'>', ed + 1)?;
        }
        let text = std::str::from_utf8(&self.data[st..ed]).ok()?;
        self.at = ed + 1;
        Some(text.trim())
    }

    /// The text up to the next `byte`, and the cursor left at it.
    /// `TryGetxmlUUIDValue` (956–991) and `TryGetXMLBinary` (993–1014) both
    /// read the text before the next `<` and then move the slice to that `<`;
    /// this is the two together, and it copies because the cursor is borrowed
    /// mutably across the two steps.
    fn take_until(&mut self, byte: u8) -> Option<String> {
        let at = self.index_of(byte, self.at)?;
        let text = std::str::from_utf8(&self.data[self.at..at])
            .ok()?
            .to_string();
        self.at = at;
        Some(text)
    }

    /// `TryGetxmlUUIDValue` (956–991): the UUID inside the element the cursor
    /// is at. The pin's own `getxmlNode` (958–959) consumes the next node and
    /// answers its trimmed tag name as `h`, and the serializer writes that
    /// name as the element the id sits under: `WriteUUID`
    /// (`SceneObjectSerializer.cs` 1843–1851) nests `<UUID>` inside
    /// `CollisionSound`, `SoundID`, `SculptTexture` and `AssetID`, so `h`
    /// opens with `UUID` or `uuid` and the element's text up to the next `<`
    /// is the id. The `old-guids` option's `<Guid>` (1845–1846) opens with
    /// neither and is refused here as there. A self-closing header answers
    /// `true` with a zero id (964–965, 978–979), which every caller here
    /// tests with `IsNotZero` and so reads as nothing.
    fn xml_uuid_value(&mut self) -> Option<Uuid> {
        let header = self.next_node()?;
        if !header.starts_with("UUID") && !header.starts_with("uuid") {
            return None;
        }
        if header.ends_with('/') {
            return Some(Uuid::nil());
        }
        let text = self.take_until(b'<')?;
        ferroan_llsd::parse_uuid_str(&text)
    }

    /// `TryGetXMLBinary` (993–1014): the base64 body of the element the cursor
    /// is at. A header with nothing before its `<`, or text that is not
    /// base64, answers `None`, as the pin's `catch` does (1006–1013).
    fn xml_binary(&mut self) -> Option<Vec<u8>> {
        let at = self.index_of(b'<', self.at)?;
        if at == 0 {
            return None;
        }
        let text = std::str::from_utf8(&self.data[self.at..at]).ok()?.trim();
        self.at = at;
        if text.is_empty() {
            return None;
        }
        use base64::{Engine as _, engine::general_purpose::STANDARD};
        STANDARD.decode(text).ok()
    }
}

/// `AssetsRequest.Execute` (118–198) over the ids [`UuidGatherer::gathered`]
/// holds, which `ArchiveWriteRequest.Save` (190–195) hands it.
///
/// Every gathered id is fetched once. An asset the source answers with `None`
/// goes to `not_found` and gets no member (146–150); an asset whose `FullID`
/// is zero takes the key's id (152–161), which is the id the member is named
/// after; and the whole loop sits inside a `try`/`catch` per id (137,
/// 179–182) that logs `[ARCHIVER]: Execute failed with {0}` and goes on, so
/// one bad asset does not stop the save. `ArchiveWriteRequest.Save` passes no
/// callback (194), so `PerformAssetsRequestCallback` (208–225) has nothing to
/// call and is not ported.
///
/// `PostProcess` (227–236) rewrites an object asset's XML under the pin's
/// `--home` option, calling `ExternalRepresentationUtils.RewriteSOP`, which
/// has no Ferroan counterpart at any of its five declarations; Q677 recorded
/// that and this row does not add one.
///
/// `source` answers `None` for an asset the service does not hold. The pin
/// caps nothing here: the 90-second timer (128–131, 185) bounds a *fetch*
/// that never answers, and a source that answers is not slow.
///
/// `previous_errors` is `m_previousErrorsCount`, the constructor's third
/// parameter (102, 109), which `ArchiveWriteRequest.Save` fills with
/// `failedIDs.Count` (192) — the gather's own [`UuidGatherer::failed_count`] —
/// and which `Execute` adds to its not-found count for the closing line (186).
/// A caller that leaves it at zero under-reports that line whenever the gather
/// failed an id, so the wiring has to pass the count the gather ended with.
///
/// The pass is refused with [`SaveError::SaveAssetBytes`] when the bytes it
/// holds pass `oar.save-asset-bytes`. The pin needs no such bound because it
/// streams: `Execute` fetches one asset (140), writes it at once (171) and
/// forces a collection every 10,000 (172–176), so it holds one body at a time.
/// This loop holds every body until [`super::save::save_oar`] runs, and the
/// `oar.save-bytes` charge there is after all of it is resident, so the bound
/// has to be charged here to bound the memory the pass takes.
pub fn request_assets<F>(
    gathered: &[(Uuid, i8)],
    previous_errors: u64,
    source: &mut F,
) -> Result<(Vec<SavedAsset>, AssetWrite), SaveError>
where
    F: FnMut(Uuid) -> Option<AssetData>,
{
    request_assets_at_cap(gathered, previous_errors, source, MAX_SAVE_ASSET_BYTES)
}

/// [`request_assets`]'s fetch loop, with the `oar.save-asset-bytes` cap as a
/// parameter.
///
/// Production passes [`MAX_SAVE_ASSET_BYTES`] and nothing else reaches this.
/// The figure is a parameter for the same reason [`super::save::save_oar_at_cap`]'s
/// is: the cap is 4 GiB, no test allocates one, and the test that drives the
/// real loop past the cap — the loop `request_assets` runs, and not a copy of
/// it — needs a cap it can reach. A test that reddens in that loop reddens on
/// the production path: `a_fetch_past_the_cap_is_refused_by_the_fetch`.
fn request_assets_at_cap<F>(
    gathered: &[(Uuid, i8)],
    previous_errors: u64,
    source: &mut F,
    cap: u64,
) -> Result<(Vec<SavedAsset>, AssetWrite), SaveError>
where
    F: FnMut(Uuid) -> Option<AssetData>,
{
    let mut members = Vec::new();
    // One struct expression rather than a default-built value and a
    // reassignment: the count the pin's constructor takes (`AssetsRequest.cs`
    // 102) goes in where it is handed, and `retained_bytes` is the one field
    // filled after the loop, from the total the loop charged.
    let mut write = AssetWrite {
        previous_errors,
        ..AssetWrite::default()
    };
    // The running total `oar.save-asset-bytes` charges against, and the figure
    // the pass reports back as [`AssetWrite::retained_bytes`].
    let mut retained = 0u64;
    for &(id, gathered_type) in gathered {
        // `m_repliesRequired == 0` returns before the timer (122–126), which
        // an empty gather already does by not entering the loop.
        let asset = match source(id) {
            Some(asset) => asset,
            None => {
                // `m_notFoundAssetUuids.Add(kvp.Key); continue;` (146–150).
                write.not_found.push(id);
                continue;
            }
        };

        // `asset.FullID.IsZero()` (152–161): the key's id replaces a zero one.
        // A key that is itself unparseable or zero is logged and recorded as
        // not found; Ferroan's keys are `Uuid`s, so that branch cannot be
        // reached and the repair is the identity.
        let asset_id = id;

        // `sbyte assetType = kvp.Value;` (163) and the
        // `assetType == AssetType.Unknown` branch (164–168): a gathered Unknown
        // type overwrites the asset's own — `asset.Type = assetType` (167) —
        // logged the way `SLUtil.AssetTypeFromCode(-1)` names it. Every other
        // case leaves `asset.Type` as the service answered, and
        // `AssetsArchiver.WriteData` (120–140) looks the extension up by that
        // field (125), so the member is named by the fetched type and only a
        // gathered Unknown replaces it.
        let type_code = if gathered_type == UNKNOWN {
            tracing::info!(
                "[ARCHIVER]: Rewriting broken asset type for {asset_id} to {}",
                asset_type_name(UNKNOWN)
            );
            UNKNOWN
        } else {
            asset.type_code
        };

        write.found.push(asset_id);
        let (path, recognized) = asset_member_path(asset_id, type_code);
        if !recognized {
            tracing::error!(
                "[ARCHIVER]: Unrecognized asset type {type_code} with uuid {asset_id}. \
                 This asset will be saved but may not load"
            );
            write.unrecognized.push(asset_id);
        }
        // `oar.save-asset-bytes`, charged before the body is retained rather
        // than after: the writer takes each body from the caller, so a charge
        // at the write would land after the whole pass was already resident.
        let body_len = asset.data.len() as u64;
        charge_asset_bytes(&mut retained, body_len, cap)?;
        members.push(SavedAsset {
            id: asset_id,
            type_code,
            path,
            data: asset.data,
        });
        write.assets_written += 1;
        if write
            .assets_written
            .is_multiple_of(LOG_ASSET_LOAD_NOTIFICATION_INTERVAL)
        {
            tracing::info!(
                "[ARCHIVER]: Added {} assets to archive",
                write.assets_written
            );
        }
    }

    // The three log lines Execute ends with (188–194). `m_timeout` is false
    // here: no source Ferroan has can be slow enough for the pin's timer, and
    // a fetch that never answers is the caller's problem, not this loop's.
    let total_errors = write.not_found.len() as u64 + write.previous_errors;
    if total_errors == 0 {
        tracing::debug!(
            "[ARCHIVER]: Successfully added all {} assets",
            write.found.len()
        );
    } else {
        tracing::debug!(
            "[ARCHIVER]: Successfully added {} assets ({} of total possible assets requested \
             were not found, were damaged or were not assets)",
            write.found.len(),
            total_errors
        );
    }
    write.retained_bytes = retained;
    Ok((members, write))
}

/// `oar.save-asset-bytes`: the bytes one fetch pass retains, charged before
/// each body is added to the list the writer takes.
///
/// The pin holds one asset at a time and counts nothing (`AssetsRequest.cs`
/// 140, 171, 172–176), so this is Ferroan's bound and not a ported one. It is
/// the same figure as `oar.save-bytes`, charged at the earlier of the two
/// points where a save's bytes are counted: the writer takes its bodies from
/// the caller, so a charge only at the write would land after the whole pass
/// was resident and could not refuse the memory it had already taken. The cap
/// is a parameter so a test can trip the refusal without a 4 GiB allocation;
/// [`request_assets_at_cap`], the loop [`request_assets`] runs, takes it and
/// [`request_assets`] passes [`MAX_SAVE_ASSET_BYTES`], and
/// `a_fetch_past_the_cap_is_refused_by_the_fetch` drives that loop past it.
///
/// What this does not bound is one `source` call: a source that answers a body
/// larger than the cap has allocated it before the charge sees its length. One
/// body is `oar.save-member-bytes`'s figure, charged at the write and bounded
/// at the gather's fetch too — `get_asset_uuids` refuses a fetched body over
/// it before the body is scanned or decoded — so the gather's own reads and
/// decodes are bounded as well; a source that answers one body larger than
/// that figure has allocated it before either bound sees its length.
fn charge_asset_bytes(total: &mut u64, added: u64, cap: u64) -> Result<(), SaveError> {
    let observed = total.saturating_add(added);
    *total = observed;
    if observed > cap {
        refuse(OAR_SAVE_ASSET_BYTES, Kind::Hard, cap, observed, OAR_ROUTE);
        return Err(SaveError::SaveAssetBytes { observed });
    }
    Ok(())
}

/// The `(id, type)` list [`crate::oar::save::save_oar`] takes as its `assets`
/// argument: every gathered id with the type its `assets/` member is named by.
///
/// The name comes from the type the asset service answered, not the one the
/// gatherer assumed. `AssetsRequest.Execute` (`AssetsRequest.cs` 163–168)
/// overwrites `asset.Type` only when the gathered type is `Unknown`, and
/// `AssetsArchiver.WriteData` (`AssetsArchiver.cs` 120–140) looks the extension
/// up by that field (125) — so the member is named by the fetched type, with
/// the gathered-`Unknown` overwrite as the only replacement.
/// [`request_assets`] applies that rule to every id it fetched and keeps the
/// result in [`SavedAsset::type_code`]; this puts it back over the gather's own
/// list so the member plan and the fetch name one member one way.
///
/// An id the service answered nothing for keeps the gatherer's type. The pin
/// writes no member for it (146–150) and so names nothing, and the name is
/// carried only so the plan still lists every gathered id and `save_oar`'s
/// `assets_missing` can report it.
///
/// The gather's own list is **not** the naming list. Handing it to `save_oar`
/// names a member by the type the gatherer assumed, which is not the type the
/// pin names it by whenever the service answers another one; the two rules then
/// stand apart and the archive carries the wrong name.
pub fn asset_naming(gathered: &[(Uuid, i8)], members: &[SavedAsset]) -> Vec<(Uuid, i8)> {
    let fetched: std::collections::HashMap<Uuid, i8> = members
        .iter()
        .map(|member| (member.id, member.type_code))
        .collect();
    gathered
        .iter()
        .map(|&(id, gathered_type)| {
            let type_code = fetched.get(&id).copied().unwrap_or(gathered_type);
            (id, type_code)
        })
        .collect()
}

/// `AssetsArchiver.LOG_ASSET_LOAD_NOTIFICATION_INTERVAL` (46).
const LOG_ASSET_LOAD_NOTIFICATION_INTERVAL: u64 = 100;

/// One `assets/` member [`request_assets`] answers, with its bytes.
#[derive(Clone, Debug)]
pub struct SavedAsset {
    /// The id the member is named after, repaired as Execute (152–161) does.
    pub id: Uuid,
    /// The type the member's extension comes from.
    pub type_code: i8,
    /// `assets/<id><extension>`, or `assets/<id>` for an unrecognized type.
    pub path: String,
    /// `AssetBase.Data`.
    pub data: Vec<u8>,
}

/// What [`request_assets`] recorded: `AssetsRequest`'s two lists (74–79) and
/// `AssetsArchiver`'s counter (51).
#[derive(Clone, Debug, Default)]
pub struct AssetWrite {
    /// `m_foundAssetUuids` (74–79): the ids a member was written for.
    pub found: Vec<Uuid>,
    /// `m_notFoundAssetUuids`: the ids the asset service answered with null.
    /// The pin writes no member for one (146–150) and does not stop the save.
    pub not_found: Vec<Uuid>,
    /// `AssetsArchiver.m_assetsWritten` (51, 136): the members written.
    pub assets_written: u64,
    /// The ids whose type `ArchiveConstants.ASSET_TYPE_TO_EXTENSION` does not
    /// know, which `AssetsArchiver.WriteData` (125) logs and still writes.
    pub unrecognized: Vec<Uuid>,
    /// `failedIDs.Count`, which `ArchiveWriteRequest.Save` passes in (192) and
    /// `Execute` adds to its own not-found count (186).
    pub previous_errors: u64,
    /// The bytes this pass holds: every retained body's length added together,
    /// the figure `oar.save-asset-bytes` charges against. Ferroan's own number
    /// rather than the pin's — `Execute` holds one asset at a time (140, 171)
    /// and collects every 10,000 (172–176) — and the reason the pass is refused
    /// rather than truncated: the bodies are already allocated when the cap
    /// bites, so an archive written from what was retained would silently hold
    /// fewer `assets/` members than the pin's would.
    pub retained_bytes: u64,
}

/// `SLUtil.AssetTypeFromCode` (AssetsRequest.cs 166), the name the pin logs for
/// a broken type.
fn asset_type_name(type_code: i8) -> &'static str {
    match type_code {
        UNKNOWN => "Unknown",
        TEXTURE => "Texture",
        SOUND => "Sound",
        CALLING_CARD => "CallingCard",
        LANDMARK => "Landmark",
        CLOTHING => "Clothing",
        OBJECT => "Object",
        NOTECARD => "Notecard",
        FOLDER => "Folder",
        LSL_TEXT => "LSLText",
        LSL_BYTECODE => "LSLBytecode",
        TEXTURE_TGA => "TextureTGA",
        BODYPART => "Bodypart",
        SOUND_WAV => "SoundWAV",
        IMAGE_TGA => "ImageTGA",
        IMAGE_JPEG => "ImageJPEG",
        ANIMATION => "Animation",
        GESTURE => "Gesture",
        SIMSTATE => "Simstate",
        MESH => "Mesh",
        SETTINGS => "Settings",
        MATERIAL => "Material",
        OS_MATERIAL => "OSMaterial",
        _ => "Unknown",
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use ferroan_types::{TextureEntry, TextureFaceSet};

    fn id(byte: u8) -> Uuid {
        Uuid::from_u128(u128::from(byte) * 0x0101_0101_0101_0101)
    }

    /// `ArchiveConstants.ASSET_TYPE_TO_EXTENSION` (105–126), one entry per
    /// line of the pin's static initialiser, in its order.
    #[test]
    fn every_asset_type_names_the_extension_the_pin_names() {
        let expected: &[(i8, &str)] = &[
            (20, "_animation.bvh"),
            (13, "_bodypart.txt"),
            (2, "_callingcard.txt"),
            (5, "_clothing.txt"),
            (8, "_folder.txt"),
            (21, "_gesture.txt"),
            (19, "_image.jpg"),
            (18, "_image.tga"),
            (3, "_landmark.txt"),
            (11, "_bytecode.lso"),
            (10, "_script.lsl"),
            (49, "_mesh.llmesh"),
            (7, "_notecard.txt"),
            (6, "_object.xml"),
            (22, "_simstate.bin"),
            (1, "_sound.ogg"),
            (17, "_sound.wav"),
            (0, "_texture.jp2"),
            (12, "_texture.tga"),
            (-2, "_material.xml"),
            (56, "_settings.bin"),
            (57, "_prmat.dat"),
        ];
        assert_eq!(ASSET_TYPE_TO_EXTENSION, expected);
        for (code, extension) in expected {
            assert_eq!(extension_for(*code), Some(*extension));
        }
    }

    /// `AssetsArchiver.WriteData` (127, 133): `assets/` plus the `FullID` plus
    /// the extension, and no extension at all for a type the table does not
    /// know.
    #[test]
    fn the_member_name_is_the_assets_path_the_id_and_the_extension() {
        let asset = id(0x11);
        let (path, recognized) = asset_member_path(asset, TEXTURE);
        assert!(recognized);
        assert_eq!(path, format!("assets/{asset}_texture.jp2"));

        let (path, recognized) = asset_member_path(asset, OBJECT);
        assert!(recognized);
        assert_eq!(path, format!("assets/{asset}_object.xml"));

        // A type with no row in the table: the pin logs and still writes the
        // member, with no extension (131–133).
        let (path, recognized) = asset_member_path(asset, 99);
        assert!(!recognized);
        assert_eq!(path, format!("assets/{asset}"));

        // `AssetType.Unknown` is in no row either, so a broken type is written
        // unextended rather than refused.
        let (path, recognized) = asset_member_path(asset, UNKNOWN);
        assert!(!recognized);
        assert_eq!(path, format!("assets/{asset}"));
    }

    #[test]
    fn the_member_id_reads_back_what_the_naming_wrote() {
        for code in [TEXTURE, OBJECT, LSL_TEXT, UNKNOWN, 99] {
            let asset = id(0x22);
            let (path, _recognized) = asset_member_path(asset, code);
            assert_eq!(asset_member_id(&path), Some(asset), "{path}");
        }
        assert_eq!(asset_member_id("objects/x.xml"), None);
        assert_eq!(asset_member_id("assets/short"), None);
    }

    /// `ToSkip` (53–222) and `AddGathered`'s first two refusals (295–299).
    #[test]
    fn the_skip_list_and_the_zero_id_are_refused() {
        let mut gatherer = UuidGatherer::new();
        // `ffffffff-ffff-ffff-ffff-ffffffffffff` is the pin's 166th literal
        // (220) and `Constants.DefaultMaterialID` the entry after it (221).
        for text in [
            "11111111-1111-0000-0000-000100bba000",
            "ffffffff-ffff-ffff-ffff-ffffffffffff",
            DEFAULT_MATERIAL_ID,
        ] {
            let Some(skipped) = Uuid::parse_str(text).ok() else {
                panic!("the pin's literal {text} does not parse");
            };
            assert!(gatherer.skip.contains(&skipped), "{text}");
            assert!(!gatherer.add_gathered(skipped, TEXTURE));
        }
        assert!(gatherer.gathered().is_empty());

        // The zero id (295–296).
        assert!(!gatherer.add_gathered(Uuid::nil(), TEXTURE));
        assert!(!gatherer.add_for_inspection(Uuid::nil()));

        // An id the list does not hold is gathered, with its type (316).
        let fresh = id(0x33);
        assert!(gatherer.add_gathered(fresh, TEXTURE));
        assert_eq!(gatherer.gathered(), &[(fresh, TEXTURE)][..]);
        // A second call for the same id answers false and keeps the entry
        // (309–310).
        assert!(!gatherer.add_gathered(fresh, SOUND));
        assert_eq!(gatherer.gathered(), &[(fresh, TEXTURE)][..]);
    }

    /// The whole 166-literal skip list, which the refusal test above samples at
    /// three ids — the pin's first (55), its 166th (220) and
    /// `Constants.DefaultMaterialID` (221). `skip_set` parses each literal with
    /// `if let Ok` and drops the ones that do not parse, so a typo that leaves a
    /// literal malformed removes that id from the set with no failure and no
    /// signal, and the gatherer then gathers an id the pin refuses; the list's
    /// own comment says it is read off the pin's text so a typo cannot pass for
    /// the list, and only a test over every literal makes that true of the
    /// Rust side. What this does **not** prove is that each literal is the pin's
    /// — a typo that yields another valid UUID parses here and is missed — and
    /// that is checked by diffing the list against `UuidGatherer.cs` 53–222 at
    /// the pin, recorded in `docs/found/Q679.md`; making it a test needs the
    /// pin's literals in a fixture, which the save oracle does not record.
    #[test]
    fn every_skip_literal_parses_and_reaches_the_set() {
        assert_eq!(
            TO_SKIP.len(),
            166,
            "the pin's list has 166 literals (53–222)"
        );
        let mut parsed = Vec::with_capacity(TO_SKIP.len() + 1);
        for text in TO_SKIP.iter().chain([DEFAULT_MATERIAL_ID].iter()) {
            let Some(id) = Uuid::parse_str(text).ok() else {
                panic!("the pin's literal {text} does not parse");
            };
            parsed.push(id);
        }
        let unique: HashSet<Uuid> = parsed.iter().copied().collect();
        assert_eq!(
            unique.len(),
            parsed.len(),
            "the list holds a repeated id, so the set is smaller than the list"
        );
        // The set is what the gatherer refuses with, so its size against the
        // list's is the whole claim: a literal `skip_set` dropped would leave
        // the set one short and the gatherer one id permissive.
        let gatherer = UuidGatherer::new();
        assert_eq!(gatherer.skip.len(), TO_SKIP.len() + 1);
        for id in &parsed {
            assert!(
                gatherer.skip.contains(id),
                "{id} is in the list and not in the set"
            );
        }
    }

    /// `AddForInspection(uuid, type)` (644–687): the nine types that need a
    /// fetch are queued, every other type is gathered as it is.
    #[test]
    fn a_typed_id_is_queued_for_the_nine_fetching_types_and_gathered_for_the_rest() {
        let mut gatherer = UuidGatherer::new();
        for code in [
            BODYPART,
            CLOTHING,
            GESTURE,
            NOTECARD,
            LSL_TEXT,
            OS_MATERIAL,
            OBJECT,
            SETTINGS,
            MATERIAL,
        ] {
            let queued = id(0x40 + u8::try_from(code.abs()).unwrap_or(0));
            gatherer.add_for_inspection_typed(queued, code);
            assert!(!gatherer.complete(), "{code} queued nothing");
            assert!(
                gatherer.gathered().is_empty(),
                "{code} was gathered, not queued"
            );
        }
        // Every other type is recorded with the type it was reached as (677).
        for code in [TEXTURE, SOUND, ANIMATION, IMAGE_JPEG, 99] {
            let gathered = id(0x60 + u8::try_from(code.abs()).unwrap_or(0));
            gatherer.add_for_inspection_typed(gathered, code);
            assert!(gatherer.gathered().contains(&(gathered, code)), "{code}");
        }
    }

    /// The three counters and the `FailedUUIDs` branch (301–308, 333–340): an
    /// uncertain id counts as a possible non-asset and any other as an error.
    #[test]
    fn a_failed_id_counts_as_an_error_or_a_possible_non_asset() {
        let mut gatherer = UuidGatherer::new();
        let failed = id(0x71);
        let uncertain = id(0x72);
        gatherer.mark_failed(failed);
        gatherer.uncertain.insert(uncertain);
        gatherer.mark_failed(uncertain);

        assert!(!gatherer.add_gathered(failed, TEXTURE));
        assert_eq!(gatherer.error_count(), 1);
        assert!(!gatherer.add_for_inspection(uncertain));
        assert_eq!(gatherer.possible_not_asset_count(), 1);
        // The same id again counts again, as the pin's four call sites do.
        assert!(!gatherer.add_gathered(failed, TEXTURE));
        assert_eq!(gatherer.error_count(), 2);
        assert_eq!(gatherer.failed_count(), 2);

        // What `report` carries, on the two fields whose gatherer value is not
        // the default: a `report` that dropped a field would leave its
        // `Default` behind, which reads the same as a copy only where the
        // gatherer's own value is the default. `asset_get_count` and the
        // non-empty `gathered` are witnessed in
        // `the_gather_records_what_the_source_answers_and_fails_what_it_does_not`,
        // and between the two every field has a value that is not zero.
        let report = gatherer.report();
        assert_eq!(report.error_count, 2);
        assert_eq!(report.possible_not_asset_count, 1);
        assert_eq!(report.failed.len(), 2);
        assert!(report.gathered.is_empty());
    }

    /// `AddForInspection(sceneObject)` (361–476) over the fields Ferroan's part
    /// carries: the texture entry's default face and its faces, the two sounds
    /// and the animations.
    #[test]
    fn the_object_pass_gathers_the_ids_the_part_carries() {
        let default_texture = id(0x81);
        let face_texture = id(0x82);
        let face_material = id(0x83);
        let mut entry = TextureEntry::new(default_texture);
        entry
            .apply_face(
                0,
                &TextureFaceSet {
                    texture_id: Some(face_texture),
                    material_id: Some(face_material),
                    ..TextureFaceSet::default()
                },
            )
            .ok();

        let mut part = crate::xml::blank_part();
        part.shape.texture = entry.to_bytes();
        part.sound = id(0x84);
        part.collision_sound = id(0x85);
        part.animations = Some(vec![crate::payloads::ObjectAnimation {
            id: id(0x86),
            name: "anim".to_string(),
            sequence: 0,
        }]);

        let mut gatherer = UuidGatherer::new();
        gatherer.add_for_scene_object(&crate::objects::ObjectGroup {
            from_item_id: Uuid::nil(),
            rez_parameter: None,
            parts: vec![part],
        });

        let got = gatherer.gathered().to_vec();
        assert!(got.contains(&(default_texture, TEXTURE)), "{got:?}");
        assert!(got.contains(&(face_texture, TEXTURE)), "{got:?}");
        assert!(got.contains(&(id(0x84), SOUND)), "{got:?}");
        assert!(got.contains(&(id(0x85), SOUND)), "{got:?}");
        assert!(got.contains(&(id(0x86), ANIMATION)), "{got:?}");
        // The face's material goes to the untyped `AddForInspection` (703), so
        // it is queued for a fetch and not gathered as a texture.
        assert!(!gatherer.complete());
        assert!(!got.contains(&(face_material, TEXTURE)), "{got:?}");
    }

    /// `AddForInspection(sceneObject)`'s extra-parameter reads (399–423) and
    /// `RecordMaterialsUuids` (467) over a part that carries all of them: the
    /// shape's sculpt and projection textures each gathered straight away as a
    /// texture, its render-material entry queued through the pin's
    /// `AddForInspection(id, Material)` (405–411), the material override's
    /// embedded id queued through the string scan (414–421), and the
    /// dyn-attribute `NormMap`/`SpecMap` pair gathered as textures (711–766).
    /// The blank part's plywood default texture (captured at pin `1052cbae82`,
    /// the pin's `PrimitiveBaseShape.DEFAULT_TEXTURE`) is gathered first, as
    /// it is for every real part — the isolation the oracle records is the
    /// deletion of the other groups, not a blank part's shape.
    #[test]
    fn the_object_pass_gathers_the_extra_params_and_dyn_attribute_ids() {
        let plywood = Uuid::parse_str("89556747-24cb-43ed-920b-47caed15465f").unwrap();
        let sculpt = id(0xe1);
        let projection = id(0xe2);
        let material = id(0xe3);
        let embedded = id(0xe4);
        let norm = id(0xe5);
        let spec = id(0xe6);
        let decoy = id(0xe7);

        // The blob is assembled through the same ported reader the viewer's
        // update path runs (`apply_extra_param`: `ReadInUpdateExtraParam` then
        // `ExtraParamsToBytes`), so the gather reads the encoding a stored part
        // actually carries. The payloads are what the readers parse: the
        // texture and the type byte `read_sculpt` (1519–1529) takes, the
        // texture and three floats `read_projection` (1531–1542) takes, and
        // the count, face and id `read_material_entries` (1555–1573) takes.
        let mut sculpt_payload = [0u8; 17];
        sculpt_payload[..16].copy_from_slice(sculpt.as_bytes());
        sculpt_payload[16] = 1;
        let mut projection_payload = [0u8; 28];
        projection_payload[..16].copy_from_slice(projection.as_bytes());
        let mut material_payload = vec![1u8, 0];
        material_payload.extend_from_slice(material.as_bytes());

        let mut part = crate::xml::blank_part();
        let mut extra =
            crate::xml::apply_extra_param(&part.shape.extra_params, 0x30, true, &sculpt_payload)
                .expect("sculpt extras");
        extra = crate::xml::apply_extra_param(&extra, 0x40, true, &projection_payload)
            .expect("projection extras");
        extra = crate::xml::apply_extra_param(&extra, 0x80, true, &material_payload)
            .expect("material extras");
        part.shape.extra_params = extra;

        // The override's text (817–842): the scan finds the id's first `-` at
        // unit 8 and reads the 36 units ending two before it, so the id sits
        // at 0 and the four trailing units carry the loop bound past the id.
        part.shape.materials = Some(crate::payloads::RenderMaterials {
            overrides: Some(vec![crate::payloads::MaterialOverride {
                te_index: 0,
                data: format!("{}tail", embedded.hyphenated()),
            }]),
        });

        // `RecordMaterialsUuids` (711–766): the namespace map, the store map
        // inside it and the array that store's own `Materials` key holds — the
        // three levels the pin reads through `DAMap.TryGetStore` (DAMap.cs
        // 275–294) — one element's `Material` map and its two keys, one as a
        // string and one as a UUID, which `AsUUID` (740, 749) takes alike. A
        // second store under another name holds an array under the same key and
        // an id the pin must not gather, so a walk that took any `Materials`
        // array it met rather than the named store would gather one too.
        //
        // The values go through `dyn_attrs_from_llsd`, the parser the DynAttrs
        // column and the OAR object reader use, and not into `DynAttrs`
        // directly: this test built the array under the namespace map before the
        // review round of 16 December and stayed green while the gather read one
        // level too high, because that is not a shape the parser keeps.
        let mut material_map = ferroan_llsd::Map::new();
        material_map.insert(
            "NormMap".to_string(),
            ferroan_llsd::Llsd::String(norm.hyphenated().to_string()),
        );
        material_map.insert("SpecMap".to_string(), ferroan_llsd::Llsd::Uuid(spec));
        let mut element = ferroan_llsd::Map::new();
        element.insert(
            "Material".to_string(),
            ferroan_llsd::Llsd::Map(material_map),
        );
        let mut decoy_material = ferroan_llsd::Map::new();
        decoy_material.insert("NormMap".to_string(), ferroan_llsd::Llsd::Uuid(decoy));
        let mut decoy_element = ferroan_llsd::Map::new();
        decoy_element.insert(
            "Material".to_string(),
            ferroan_llsd::Llsd::Map(decoy_material),
        );
        let mut store = ferroan_llsd::Map::new();
        store.insert(
            "Materials".to_string(),
            ferroan_llsd::Llsd::Array(vec![ferroan_llsd::Llsd::Map(element)]),
        );
        let mut decoy_store = ferroan_llsd::Map::new();
        decoy_store.insert(
            "Materials".to_string(),
            ferroan_llsd::Llsd::Array(vec![ferroan_llsd::Llsd::Map(decoy_element)]),
        );
        let mut namespace = ferroan_llsd::Map::new();
        namespace.insert("Materials".to_string(), ferroan_llsd::Llsd::Map(store));
        namespace.insert(
            "MaterialsDecoy".to_string(),
            ferroan_llsd::Llsd::Map(decoy_store),
        );
        let mut namespaces = ferroan_llsd::Map::new();
        namespaces.insert("OpenSim".to_string(), ferroan_llsd::Llsd::Map(namespace));
        part.dyn_attrs = Some(
            crate::payloads::dyn_attrs_from_llsd(ferroan_llsd::Llsd::Map(namespaces))
                .expect("the namespace, store and array the parser keeps"),
        );

        let mut gatherer = UuidGatherer::new();
        gatherer.add_for_scene_object(&crate::objects::ObjectGroup {
            from_item_id: Uuid::nil(),
            rez_parameter: None,
            parts: vec![part],
        });

        // The drain gathers each queued id with the type the source answers —
        // the pin's `GetAssetUuids` records `asset.Type` (594–595), not the
        // type the queue call passed — and short data names nothing further.
        let mut source = |asked: Uuid| match asked {
            x if x == material => Some(AssetData {
                type_code: OS_MATERIAL,
                data: b"<Material/>".to_vec(),
            }),
            x if x == embedded => Some(AssetData {
                type_code: TEXTURE,
                data: b"override-bytes".to_vec(),
            }),
            _ => None,
        };
        gatherer.gather_all(&mut source);

        // The order the pass reaches them in: the plywood default and the two
        // shape textures and the dyn-attribute pair gathered straight away,
        // then the render-material entry, then the override's embedded id,
        // each with its fetched type.
        assert_eq!(
            gatherer.gathered(),
            &[
                (plywood, TEXTURE),
                (sculpt, TEXTURE),
                (projection, TEXTURE),
                (norm, TEXTURE),
                (spec, TEXTURE),
                (material, OS_MATERIAL),
                (embedded, TEXTURE),
            ][..],
            "{:?}",
            gatherer.gathered()
        );
        assert!(gatherer.complete());
        assert_eq!(gatherer.asset_get_count(), 2);
        assert_eq!(gatherer.error_count(), 0);
        // The embedded id's uncertain mark (702–721) clears with its fetch.
        assert!(!gatherer.uncertain.contains(&embedded));
        // The other store's id is in neither the gather nor the fetch: the pin
        // opens the store by name (717), and so does this walk.
        assert!(
            !gatherer.gathered().iter().any(|(found, _)| *found == decoy),
            "the decoy store was gathered: {:?}",
            gatherer.gathered()
        );
    }

    /// An array where the store belongs is not a shape a part carries, and the
    /// gather answers nothing for it.
    ///
    /// `dyn_attrs_from_llsd` (`crates/ferroan-scene/src/payloads.rs` 315–326)
    /// keeps a namespace value that is a map and, inside each namespace, a store
    /// value that is a map, so a document whose `OpenSim` namespace holds the
    /// `Materials` array directly comes back with an empty namespace and the id
    /// nowhere in it. The pin deletes the same entry: `DAMap.SanitiseMap`
    /// (`DAMap.cs` 125–172) removes a namespace entry whose value is not an
    /// `OSDMap` (131–149) and then a store entry whose value is not one either
    /// (152–171), and `RecordMaterialsUuids` reads through `TryGetStore` (719),
    /// which casts the store to an `OSDMap`. This is the shape the gather read before the review
    /// round of 16 December, and the test that built it directly stayed green
    /// while the walk missed the real one.
    #[test]
    fn a_materials_array_where_the_store_belongs_gathers_nothing() {
        let norm = id(0xf1);
        let mut material = ferroan_llsd::Map::new();
        material.insert("NormMap".to_string(), ferroan_llsd::Llsd::Uuid(norm));
        let mut element = ferroan_llsd::Map::new();
        element.insert("Material".to_string(), ferroan_llsd::Llsd::Map(material));
        let mut namespace = ferroan_llsd::Map::new();
        namespace.insert(
            "Materials".to_string(),
            ferroan_llsd::Llsd::Array(vec![ferroan_llsd::Llsd::Map(element)]),
        );
        let mut namespaces = ferroan_llsd::Map::new();
        namespaces.insert("OpenSim".to_string(), ferroan_llsd::Llsd::Map(namespace));

        let mut part = crate::xml::blank_part();
        part.dyn_attrs = Some(
            crate::payloads::dyn_attrs_from_llsd(ferroan_llsd::Llsd::Map(namespaces))
                .expect("a map namespace is kept"),
        );
        let kept = part
            .dyn_attrs
            .as_ref()
            .unwrap()
            .namespaces
            .get("OpenSim")
            .and_then(ferroan_llsd::Llsd::as_map)
            .unwrap();
        assert!(
            kept.is_empty(),
            "the parser kept the array where the store belongs: {kept:?}"
        );

        let mut gatherer = UuidGatherer::new();
        gatherer.add_for_scene_object(&crate::objects::ObjectGroup {
            from_item_id: Uuid::nil(),
            rez_parameter: None,
            parts: vec![part],
        });
        let mut source = |_: Uuid| None;
        gatherer.gather_all(&mut source);
        assert!(
            !gatherer.gathered().iter().any(|(found, _)| *found == norm),
            "the gather read an array where the store belongs: {:?}",
            gatherer.gathered()
        );
    }

    /// `GetAssetUuids` (538–642): a fetched asset is gathered with the type the
    /// service answers, a null one is failed and counted, and empty data is an
    /// error rather than a gather.
    #[test]
    fn the_gather_records_what_the_source_answers_and_fails_what_it_does_not() {
        let found = id(0x91);
        let missing = id(0x92);
        let empty = id(0x93);
        let mut gatherer = UuidGatherer::new();
        for queued in [found, missing, empty] {
            gatherer.queue.push_back(queued);
            gatherer.queued.insert(queued);
        }

        let mut source = |asked: Uuid| match asked {
            x if x == found => Some(AssetData {
                type_code: TEXTURE,
                data: vec![0u8; 40],
            }),
            x if x == empty => Some(AssetData {
                type_code: TEXTURE,
                data: Vec::new(),
            }),
            _ => None,
        };
        gatherer.gather_all(&mut source);

        assert!(gatherer.complete());
        assert_eq!(gatherer.gathered(), &[(found, TEXTURE)][..]);
        assert_eq!(gatherer.asset_get_count(), 2);
        // The null asset (569–578) and the empty one (586–592) are both errors.
        assert_eq!(gatherer.error_count(), 2);
        assert_eq!(gatherer.failed_count(), 2);
        // The rest of what `report` carries, on the two fields the test above
        // leaves at their default. `AssetReport` is the gather's record only:
        // the fetch's four — `m_foundAssetUuids`, `m_notFoundAssetUuids`,
        // `m_assetsWritten` and the unrecognized-type record — are
        // `AssetWrite`'s, and an earlier shape of this struct carried them too
        // with `report` the only place they were built, filling all four empty
        // while the doc named them the pin's.
        let report = gatherer.report();
        assert_eq!(report.failed.len(), 2);
        assert_eq!(report.gathered, vec![(found, TEXTURE)]);
        assert_eq!(report.error_count, 2);
        assert_eq!(report.asset_get_count, 2);
        assert_eq!(report.possible_not_asset_count, 0);
    }

    /// `RecordEmbeddedAssetDataUuids` (790–815): a UUID written inside text is
    /// queued as uncertain and gathered on the next drain.
    #[test]
    fn an_embedded_uuid_in_asset_data_is_queued_as_uncertain() {
        let embedded = id(0xa1);
        let text = embedded.hyphenated().to_string();
        let bytes = text.as_bytes();
        // The scan starts at index 8 and reads 36 units ending two before the
        // `-` it finds, so the id has to sit at 8 with room for the whole
        // window inside the buffer.
        let mut data = vec![b'x'; 60];
        data[8..8 + bytes.len()].copy_from_slice(bytes);

        let mut gatherer = UuidGatherer::new();
        gatherer.record_embedded_asset_data(&data);
        assert!(gatherer.uncertain.contains(&embedded));
        assert!(!gatherer.complete());

        // The short-buffer form returns without scanning (819–820).
        let mut short = UuidGatherer::new();
        short.record_embedded_asset_data_text(&"a".repeat(35));
        assert!(short.complete());
        // The loop bound is `Length - 28` (823), so a `-` at unit 16 of a
        // 44-unit string is never examined; four more units put it inside.
        let mut long = UuidGatherer::new();
        long.record_embedded_asset_data_text(&format!("{}{text}bbbb", "a".repeat(8)));
        assert!(long.uncertain.contains(&embedded));
    }

    /// `RecordMaterialAssetUuids` (1289–1309), reached from the `OS_MATERIAL`
    /// arm of `GetAssetUuids`'s type switch (617–618): the walk reads a
    /// material asset's own bytes for the lowercase `<uuid>` elements LLSD
    /// writes and gathers each one that parses and is not zero as
    /// `AssetType.Texture` (1304–1305). The element's spelling is the LLSD one
    /// the captured login fixtures carry — `fixtures/login/reply-keys-search.llsd`
    /// writes `<uuid>00000000-0000-4000-8000-000000000001</uuid>` — and the
    /// walk skips what the pin skips: a closing tag (1293–1294), a self-closing
    /// one (1297–1298), and an uppercase `<UUID>`, which is the SOP
    /// serializer's spelling and not `uuidB` (1296). Without this test the only
    /// `OS_MATERIAL` data the suite feeds is `b"<Material/>"`, which names
    /// nothing, so a scanner that gathered no id at all would leave every test
    /// green.
    #[test]
    fn a_material_assets_uuid_elements_are_gathered_as_textures() {
        let held = id(0xd1);
        let queued = id(0xd2);
        // The uppercase element carries an id of its own, not `held`'s: a walk
        // that gathered the same id twice leaves one entry either way, so with
        // one id in both spellings the test could not tell a walk that read
        // `uuidB` from one that read `UUID` as well. That is what the first
        // version of this test did, and the mutation that widened the prefix
        // test passed it green.
        let upper = id(0xd3);
        let data = format!(
            "<llsd><map><key>texture_id</key><uuid>{held}</uuid>\
             <key>spelling</key><UUID>{upper}</UUID><key>none</key><uuid/>\
             </map></llsd>"
        );

        let mut gatherer = UuidGatherer::new();
        gatherer.add_for_inspection(queued);
        let mut source = |asked: Uuid| match asked {
            x if x == queued => Some(AssetData {
                type_code: OS_MATERIAL,
                data: data.as_bytes().to_vec(),
            }),
            _ => None,
        };
        gatherer.gather_all(&mut source);

        // The queued id first, with the type the source answered (594–595),
        // then the one the walk read out of its bytes. `upper` is not in the
        // list: `uuidB` (1296) is the lowercase spelling, so a walk that read
        // the SOP one as well gathers a third entry and reddens this.
        assert_eq!(
            gatherer.gathered(),
            &[(queued, OS_MATERIAL), (held, TEXTURE)][..],
            "{:?}",
            gatherer.gathered()
        );
        assert!(gatherer.complete());
    }

    /// `AssetsRequest.Execute` (118–198): the members in gather order, the
    /// not-found list, and the unrecognized-type record.
    #[test]
    fn the_request_writes_the_found_ids_and_records_the_rest() {
        let first = id(0xb1);
        let second = id(0xb2);
        let third = id(0xb3);
        let gathered = [(first, TEXTURE), (second, OBJECT), (third, 99)];
        let mut source = |asked: Uuid| match asked {
            x if x == second => Some(AssetData {
                type_code: OBJECT,
                data: b"<SceneObjectGroup/>".to_vec(),
            }),
            x if x == third => Some(AssetData {
                type_code: 99,
                data: vec![7u8; 36],
            }),
            _ => None,
        };
        // The gather holds no failed id here, and the count the caller passes
        // is the pin's `m_previousErrorsCount` (102, 109) whatever it is: this
        // one passes 2 so the field is proved to carry it rather than to be
        // overwritten by the default.
        let (members, write) = request_assets(&gathered, 2, &mut source)
            .expect("two small assets are under every cap");

        // The source answers the second and the third and not the first, so
        // the first is the not-found one and the members follow the gather
        // order (134).
        assert_eq!(members.len(), 2);
        assert_eq!(members[0].path, format!("assets/{second}_object.xml"));
        assert_eq!(members[0].data, b"<SceneObjectGroup/>");
        assert_eq!(members[1].path, format!("assets/{third}"));
        assert_eq!(write.found, vec![second, third]);
        assert_eq!(write.not_found, vec![first]);
        assert_eq!(write.assets_written, 2);
        assert_eq!(write.unrecognized, vec![third]);
        // `m_previousErrorsCount` (109) carries the caller's count into the
        // term `Execute` adds at 186, so the closing line's total is the
        // gather's failed ids plus this one's.
        assert_eq!(write.previous_errors, 2);
    }

    /// The `assets/` member's extension comes from the fetched asset's own
    /// type: `AssetsRequest.Execute` rewrites `asset.Type` only when the
    /// gathered type is `Unknown` (163–168, the overwrite at 167), and
    /// `AssetsArchiver.WriteData` (120–140) looks the extension up by that
    /// field (125), writing the name without an extension for a type the table
    /// does not know (131–133). A service answering a different type than the
    /// gatherer assumed therefore names the member by what it answered; the
    /// fixture's recording answers matching types (its `asked` block is seeded
    /// from the same literals), so this test is the only thing pinning the
    /// source of the extension.
    #[test]
    fn the_member_takes_its_extension_from_the_fetched_type() {
        let gathered_sound = id(0xc1);
        let gathered_unknown = id(0xc2);
        let gathered = [(gathered_sound, SOUND), (gathered_unknown, UNKNOWN)];
        let mut source = |asked: Uuid| match asked {
            x if x == gathered_sound || x == gathered_unknown => Some(AssetData {
                type_code: TEXTURE,
                data: b"texture-bytes".to_vec(),
            }),
            _ => None,
        };
        let (members, write) =
            request_assets(&gathered, 0, &mut source).expect("one small asset is under every cap");

        // The gathered SOUND id answers a Texture asset: the member is named
        // by the fetched type, and `SavedAsset` carries it.
        assert_eq!(
            members[0].path,
            format!("assets/{gathered_sound}_texture.jp2")
        );
        assert_eq!(members[0].type_code, TEXTURE);
        // The gathered UNKNOWN id's fetched type is overwritten by the pin's
        // rewrite (167): the member is named without an extension and the
        // unrecognized-type record fires for it.
        assert_eq!(members[1].path, format!("assets/{gathered_unknown}"));
        assert_eq!(members[1].type_code, UNKNOWN);
        assert_eq!(write.found, vec![gathered_sound, gathered_unknown]);
        assert_eq!(write.unrecognized, vec![gathered_unknown]);
        assert!(write.not_found.is_empty());
    }

    /// `asset_member_id` answers `None` where byte 36 of the name falls inside
    /// a multi-byte character: the id span is read with `get`, not a slice, and
    /// a name straddling like this comes from an archive member or another
    /// writer, never from `member_plan`, which builds every `assets/` path from
    /// a [`Uuid`]'s own hyphenated form.
    #[test]
    fn asset_member_id_refuses_a_name_whose_id_span_straddles_a_character() {
        // Thirty-five ASCII characters and then a two-byte one: byte 36 is its
        // second, so the span [0, 36) ends mid-character.
        let mut name = "a".to_string();
        for _ in 0..34 {
            name.push('a');
        }
        name.push('é');
        name.push_str("_texture.jp2");
        let path = format!("assets/{name}");
        assert!(asset_member_id(&path).is_none());

        // A name `member_plan` builds still parses, and short or foreign paths
        // still answer `None`.
        let good = format!("assets/{}_texture.jp2", id(0xd1));
        assert_eq!(asset_member_id(&good), Some(id(0xd1)));
        assert!(asset_member_id("objects/x.xml").is_none());
        assert!(asset_member_id("assets/short").is_none());
    }

    /// `GetAssetUuids` (538–642) over a stored object asset, and the four
    /// nested-`UUID` paths of `RecordSceneObjectAssetUuids` (1039–1224): the
    /// collision sound (1081–1086), the sound (1088–1093), the sculpt texture
    /// (1095–1101) and the task inventory's item assets (1198–1212), which the
    /// untyped `AddForInspection` (1207) queues for the fetch to answer the
    /// type.
    ///
    /// The element shape is the pin's writer's and the captured one's:
    /// `WriteUUID` (`SceneObjectSerializer.cs` 1843–1851) nests the id under
    /// `UUID`, `WriteTaskInventory` (1891–1901) wraps the item's `AssetID`,
    /// and the serialise cases `fixtures/oar-save/save.json` records from
    /// Pin10's `SOPToXml2` carry the same nesting (there with a zero id,
    /// which the gatherer refuses). The ids are this test's literals; the
    /// gathered type of each is the pin branch's assignment
    /// (`GatheredUuids[id] = (sbyte)AssetType.Sound` 1085 and 1092,
    /// `.Texture` 1099). The `TextureEntry` body is a `TextureEntry`'s own
    /// bytes and the `SOPAnims` body the layout the pin's reader walks
    /// (1054–1077): a two-byte little-endian count, then per entry a 16-byte
    /// id, a one-byte name length and the name, both base64ed as
    /// `WriteBytes` (1872–1881) writes them.
    #[test]
    fn the_stored_object_scan_gathers_the_four_nested_uuid_ids() {
        use base64::{Engine as _, engine::general_purpose::STANDARD};

        let object_id = id(0xc1);
        let collision = id(0xc2);
        let sound = id(0xc3);
        let sculpt = id(0xc4);
        let default_texture = id(0xc5);
        let animation = id(0xc6);
        let task_asset = id(0xc7);

        let entry = TextureEntry::new(default_texture);
        let texture_body = STANDARD.encode(entry.to_bytes());
        let mut anim_body = 1u16.to_le_bytes().to_vec();
        anim_body.extend_from_slice(animation.as_bytes());
        anim_body.push(u8::try_from(b"anim".len()).unwrap());
        anim_body.extend_from_slice(b"anim");
        let anim_body = STANDARD.encode(anim_body);

        let xml = format!(
            "<SceneObjectGroup><SceneObjectPart Name=\"t\">\
             <CollisionSound><UUID>{collision}</UUID></CollisionSound>\
             <CollisionSoundVolume>0</CollisionSoundVolume>\
             <SoundID><UUID>{sound}</UUID></SoundID>\
             <SoundGain>0</SoundGain>\
             <Shape><SculptTexture><UUID>{sculpt}</UUID></SculptTexture></Shape>\
             <TextureEntry>{texture_body}</TextureEntry>\
             <SOPAnims>{anim_body}</SOPAnims>\
             </SceneObjectPart>\
             <TaskInventory><TaskInventoryItem>\
             <AssetID><UUID>{task_asset}</UUID></AssetID>\
             </TaskInventoryItem></TaskInventory>\
             </SceneObjectGroup>"
        );

        let mut gatherer = UuidGatherer::new();
        gatherer.add_for_inspection(object_id);
        let mut source = |asked: Uuid| match asked {
            x if x == object_id => Some(AssetData {
                type_code: OBJECT,
                data: xml.as_bytes().to_vec(),
            }),
            x if x == task_asset => Some(AssetData {
                type_code: NOTECARD,
                data: vec![b'n'; 40],
            }),
            _ => None,
        };
        gatherer.gather_all(&mut source);

        // The object first, recorded with the type the fetch answered, then
        // the scan's finds in document order, then the task inventory's item
        // id, which the drain fetches last and records with its own type.
        assert_eq!(
            gatherer.gathered(),
            &[
                (object_id, OBJECT),
                (collision, SOUND),
                (sound, SOUND),
                (sculpt, TEXTURE),
                (default_texture, TEXTURE),
                (animation, ANIMATION),
                (task_asset, NOTECARD),
            ][..],
            "{:?}",
            gatherer.gathered()
        );
        assert!(gatherer.complete());
        assert_eq!(gatherer.asset_get_count(), 2);
        assert_eq!(gatherer.error_count(), 0);
    }

    /// The stored-object scan's `ExtraParams` branch (1101–1144): the blob's
    /// projection texture gathered straight away and its render-material
    /// entries queued through the pin's `AddForInspection(id, Material)`.
    /// The pin's sculpt read in this branch is commented out — the
    /// `/* multiple store ... */` block at 1131–1139 — so a sculpt texture
    /// the blob carries is gathered nowhere here; a stored part's
    /// `<SculptTexture>` element is the branch above it (1084–1091). The blob
    /// is assembled through the same ported reader the live-path test uses.
    #[test]
    fn the_stored_object_scan_gathers_the_extra_params_projection_and_materials() {
        use base64::{Engine as _, engine::general_purpose::STANDARD};

        let object_id = id(0xf1);
        let sculpt = id(0xf2);
        let projection = id(0xf3);
        let material = id(0xf4);

        let mut sculpt_payload = [0u8; 17];
        sculpt_payload[..16].copy_from_slice(sculpt.as_bytes());
        sculpt_payload[16] = 1;
        let mut projection_payload = [0u8; 28];
        projection_payload[..16].copy_from_slice(projection.as_bytes());
        let mut material_payload = vec![1u8, 0];
        material_payload.extend_from_slice(material.as_bytes());

        let mut extra = crate::xml::apply_extra_param(&[0], 0x30, true, &sculpt_payload)
            .expect("sculpt extras");
        extra = crate::xml::apply_extra_param(&extra, 0x40, true, &projection_payload)
            .expect("projection extras");
        extra = crate::xml::apply_extra_param(&extra, 0x80, true, &material_payload)
            .expect("materials");
        let extra_body = STANDARD.encode(&extra);

        let xml = format!(
            "<SceneObjectGroup><SceneObjectPart Name=\"t\">\
             <ExtraParams>{extra_body}</ExtraParams>\
             </SceneObjectPart></SceneObjectGroup>"
        );

        let mut gatherer = UuidGatherer::new();
        gatherer.add_for_inspection(object_id);
        let mut source = |asked: Uuid| match asked {
            x if x == object_id => Some(AssetData {
                type_code: OBJECT,
                data: xml.as_bytes().to_vec(),
            }),
            x if x == material => Some(AssetData {
                type_code: OS_MATERIAL,
                data: b"<Material/>".to_vec(),
            }),
            _ => None,
        };
        gatherer.gather_all(&mut source);

        // The object first, recorded with the type the fetch answered, then
        // the projection texture the blob's `0x40` block names, then the
        // queued material entry with its fetched type. The blob's sculpt
        // texture (`0x30` block) is in no list: the pin's read of it in this
        // branch is the commented-out block above.
        assert_eq!(
            gatherer.gathered(),
            &[
                (object_id, OBJECT),
                (projection, TEXTURE),
                (material, OS_MATERIAL),
            ][..],
            "{:?}",
            gatherer.gathered()
        );
        assert!(gatherer.complete());
        assert_eq!(gatherer.asset_get_count(), 2);
        assert_eq!(gatherer.error_count(), 0);
    }

    /// `TryGetxmlUUIDValue`'s three refusals (956–991), read off the pin: a
    /// self-closing `<UUID/>` answers `true` with a zero id (964–965,
    /// 978–979), which every caller's `IsNotZero` reads as nothing while the
    /// walk carries on to the next element; an element whose text is flat
    /// leaves the next header at the closing tag, which opens with neither
    /// `UUID` nor `uuid`; and the `old-guids` option's `<Guid>` element
    /// (`WriteUUID` 1845–1846) is not a header the pin accepts either. The
    /// fourth element here, a nested `UUID`, gathers, so the refusals are the
    /// element's own and not a walk that stopped.
    #[test]
    fn the_nested_uuid_readers_refuse_what_the_pin_refuses() {
        let object_id = id(0xc8);
        let gathered_id = id(0xc9);
        let flat_id = id(0xca);
        let guid_id = id(0xcb);

        let xml = format!(
            "<SceneObjectGroup>\
             <CollisionSound><UUID/></CollisionSound>\
             <CollisionSound><UUID>{gathered_id}</UUID></CollisionSound>\
             <SoundID>{flat_id}</SoundID>\
             <SculptTexture><Guid>{guid_id}</Guid></SculptTexture>\
             </SceneObjectGroup>"
        );

        let mut gatherer = UuidGatherer::new();
        gatherer.add_for_inspection(object_id);
        let mut source = |asked: Uuid| match asked {
            x if x == object_id => Some(AssetData {
                type_code: OBJECT,
                data: xml.as_bytes().to_vec(),
            }),
            _ => None,
        };
        gatherer.gather_all(&mut source);

        assert_eq!(
            gatherer.gathered(),
            &[(object_id, OBJECT), (gathered_id, SOUND)][..],
            "{:?}",
            gatherer.gathered()
        );
        assert!(gatherer.complete());
        assert_eq!(gatherer.error_count(), 0);
    }

    /// The `oar.save-asset-members` gate in the gatherer itself: the cap
    /// bounds the ids the asset bytes name, admitted at the sets that hold
    /// them, so a region whose objects reach enough assets cannot grow the
    /// gatherer without bound while `check_plan` counts the members
    /// afterwards. The pin caps nothing (`GatheredUuids` is a `Dictionary`
    /// with no ceiling, `UuidGatherer.cs` 233), so this is Ferroan's bound:
    /// a refusal reports through `ferroan_diag` and the gatherer goes on with
    /// what it holds.
    #[test]
    fn the_gatherer_refuses_ids_past_the_asset_member_cap() {
        let mut gatherer = UuidGatherer::new();
        for index in 0..MAX_SAVE_ASSET_MEMBERS {
            assert!(
                gatherer.add_gathered(Uuid::from_u128(u128::from(index) + 1), TEXTURE),
                "id {index} was refused before the cap"
            );
        }
        let over = Uuid::from_u128(u128::from(MAX_SAVE_ASSET_MEMBERS) + 1);
        let before = crate::parcels::limit_hits(OAR_SAVE_ASSET_MEMBERS, "refuse");

        // The gathered list and the queue refuse the id past the cap, and
        // the gatherer keeps what it holds.
        assert!(!gatherer.add_gathered(over, TEXTURE));
        assert!(!gatherer.add_for_inspection(over));
        assert!(gatherer.complete());
        assert_eq!(gatherer.gathered().len(), MAX_SAVE_ASSET_MEMBERS as usize);

        // The embedded scans' walk refuses the same id at the window its
        // 790–815 loop examines — the id eight units in, under the `-` at
        // the walk's first hit — and leaves nothing behind.
        let mut data = vec![b'x'; 60];
        let text = over.hyphenated().to_string();
        data[8..8 + text.len()].copy_from_slice(text.as_bytes());
        gatherer.record_embedded_asset_data(&data);
        assert!(!gatherer.uncertain.contains(&over));
        assert!(gatherer.complete());
        assert_eq!(gatherer.gathered().len(), MAX_SAVE_ASSET_MEMBERS as usize);

        // Three refusals above, one report each, and a parallel test of
        // another gate may add to the count, so the range starts at three.
        let reports = crate::parcels::limit_hits(OAR_SAVE_ASSET_MEMBERS, "refuse") - before;
        assert!(reports >= 3, "{reports} reports for three refusals");
    }

    /// `oar.save-asset-bytes`, and the half of it a test can reach: the pass
    /// charges every body it retains, in the loop, and reports the figure it
    /// charged. The writer takes its bodies from the caller, so a charge only
    /// at the write would land after the whole pass was resident and could not
    /// refuse the memory it had already taken; `retained_bytes` is the witness
    /// that the loop is where the charge happens.
    #[test]
    fn the_fetch_charges_every_body_it_retains() {
        let first = id(0xe1);
        let second = id(0xe2);
        let third = id(0xe3);
        let mut gatherer = UuidGatherer::new();
        assert!(gatherer.add_gathered(first, TEXTURE));
        assert!(gatherer.add_gathered(second, TEXTURE));
        assert!(gatherer.add_gathered(third, TEXTURE));
        let gathered = gatherer.gathered().to_vec();

        // Three different lengths, so a charge that added one body twice, or
        // only some of them, reads differently from one that added each. The
        // size comes from the id and not from a counter, so the assertion does
        // not depend on the order the gather answers them in.
        let mut source = |queried: Uuid| {
            let len = match queried {
                x if x == first => 7usize,
                x if x == second => 19,
                _ => 23,
            };
            Some(AssetData {
                type_code: TEXTURE,
                data: vec![b'a'; len],
            })
        };
        let (members, write) = request_assets(&gathered, 0, &mut source)
            .expect("three small bodies are under every cap");

        assert_eq!(members.len(), 3);
        let expected = 7u64 + 19 + 23;
        assert_eq!(
            write.retained_bytes, expected,
            "the pass holds {expected} bytes but charged {}",
            write.retained_bytes
        );
        // Not zero by default: `AssetWrite` derives `Default`, so a loop that
        // never charged would leave the field at 0 and the assertion above is
        // the one that reddens.
        assert_ne!(write.retained_bytes, 0);
    }

    /// The refusal at its helper, at a cap a test can reach: the error variant,
    /// its readout and the figure the total carries. The loop's own refusal is
    /// `a_fetch_past_the_cap_is_refused_by_the_fetch`'s — the loop `request_assets`
    /// runs, driven past a reachable cap — and what the loop charges is
    /// `the_fetch_charges_every_body_it_retains`'s.
    #[test]
    fn a_fetch_over_the_byte_cap_is_refused_and_reports() {
        let mut total = 0u64;
        charge_asset_bytes(&mut total, 6, 10).expect("six is under ten");
        assert_eq!(total, 6);

        let before = crate::parcels::limit_hits(OAR_SAVE_ASSET_BYTES, "refuse");
        let error = charge_asset_bytes(&mut total, 5, 10).unwrap_err();
        assert!(
            matches!(error, SaveError::SaveAssetBytes { observed } if observed == 11),
            "{error}"
        );
        // The message names this bound and not `oar.save-bytes`, which is
        // charged at the write for the same bytes.
        assert!(error.to_string().contains(OAR_SAVE_ASSET_BYTES), "{error}");
        assert!(!error.to_string().contains("archive bytes"), "{error}");
        // `a_fetch_past_the_cap_is_refused_by_the_fetch` drives the loop and
        // reports this id twice, and either may run beside this one, so this is
        // a floor and not the exact count. Both refusals flow through the one
        // `refuse` call in `charge_asset_bytes`, so deleting that call reddens
        // this floor and the loop test's presence check together.
        let reports = crate::parcels::limit_hits(OAR_SAVE_ASSET_BYTES, "refuse") - before;
        assert!(reports >= 1, "{reports} reports for one refusal");
        // The refused figure is the one the total carries, so a readout and a
        // later charge agree.
        assert_eq!(total, 11);
    }

    /// `oar.save-member-bytes` at the gather: one fetched body is bounded
    /// before it is scanned or decoded, and the id is refused — not gathered,
    /// counted as an error and failed — while the gather goes on with the rest.
    /// The figure is 1536 MiB and no test allocates one, which is why
    /// `get_asset_uuids` takes the cap as a parameter, the shape
    /// `save_oar_at_cap` and `request_assets_at_cap` take; [`gather_next`]
    /// passes [`MAX_SAVE_MEMBER_BYTES`].
    ///
    /// The over-cap body is an object's XML whose `<SculptTexture>` names a
    /// nested texture id: had the bound not refused the body, the scan would
    /// have gathered that id, so the assertions below tell a bound that ran
    /// before the scan from one that ran after it or not at all. The under-cap
    /// body is the same XML, which sits exactly at the cap and is not over it,
    /// and is fetched, gathered and scanned.
    #[test]
    fn the_gather_refuses_a_fetched_body_over_the_member_cap() {
        let over = id(0xd1);
        let under = id(0xd2);
        let nested = id(0xd3);
        let mut gatherer = UuidGatherer::new();

        let xml = format!(
            "<SceneObjectGroup><SceneObjectPart>\
             <SculptTexture><UUID>{nested}</UUID></SculptTexture>\
             </SceneObjectPart></SceneObjectGroup>"
        );
        // The cap is the bare XML's own length, so the padded body is over it
        // and the bare one is exactly at it.
        let cap = xml.len() as u64;
        let padded = format!("{xml}<Pad>{}</Pad>", "p".repeat(20));
        let mut source = |queried: Uuid| match queried {
            x if x == over => Some(AssetData {
                type_code: OBJECT,
                data: padded.as_bytes().to_vec(),
            }),
            x if x == under => Some(AssetData {
                type_code: OBJECT,
                data: xml.as_bytes().to_vec(),
            }),
            _ => None,
        };

        let before = crate::parcels::limit_hits(OAR_SAVE_MEMBER_BYTES, "refuse");
        gatherer.get_asset_uuids(over, &mut source, cap);
        // The id is refused: not gathered, failed, and counted as an error the
        // way the pin's empty data (586–592) is. The fetch still counted — the
        // source answered — and the scan never ran, so the nested id the body
        // names is gathered nowhere.
        assert!(!gatherer.contains_gathered(over));
        assert!(gatherer.failed.contains(&over));
        assert_eq!(gatherer.error_count(), 1);
        assert_eq!(gatherer.asset_get_count(), 1);
        assert!(gatherer.gathered().is_empty());
        assert!(!gatherer.contains_gathered(nested));
        // The state above is the witness that the bound refused the id. The
        // write side's `check_body` refuses this same id in two tests of its own
        // and may run beside this one, so the report count is a floor and not
        // the exact count.
        let reports = crate::parcels::limit_hits(OAR_SAVE_MEMBER_BYTES, "refuse") - before;
        assert!(reports >= 1, "{reports} reports for one refusal");

        // The gather goes on: the under-cap body is fetched, gathered and
        // scanned, and the nested id it names is gathered as a texture.
        gatherer.get_asset_uuids(under, &mut source, cap);
        assert_eq!(
            gatherer.gathered(),
            &[(under, OBJECT), (nested, TEXTURE)][..],
            "{:?}",
            gatherer.gathered()
        );
        assert_eq!(gatherer.error_count(), 1, "the under-cap body is no error");
        assert_eq!(gatherer.asset_get_count(), 2);
    }

    /// The gather loop's own refusal, from the loop and not from the per-id
    /// function: at a cap a test can reach, [`gather_all_at_cap`] — the drain
    /// loop [`gather_all`] runs, and not a copy of it — refuses the over-cap
    /// id and gathers the under-cap one, threading the cap to every fetch. The
    /// production cap is 1536 MiB and no test allocates one, which is why the
    /// loop takes the figure as a parameter, the shape `save_oar_at_cap` and
    /// `request_assets_at_cap` take; `gather_all` reaches it with
    /// [`MAX_SAVE_MEMBER_BYTES`] and nothing else. The per-id witness is
    /// `the_gather_refuses_a_fetched_body_over_the_member_cap`'s; this is the
    /// loop's, and the path a caller's gathers run — both ids queued as a
    /// part's pass would queue them, the over-cap body an object's XML naming
    /// a nested texture the scan would gather had the bound not refused it.
    #[test]
    fn a_gather_past_the_cap_is_refused_by_the_loop() {
        let over = id(0xe6);
        let under = id(0xe7);
        let nested_over = id(0xe8);
        let nested_under = id(0xe9);
        let mut gatherer = UuidGatherer::new();
        assert!(gatherer.add_for_inspection(over));
        assert!(gatherer.add_for_inspection(under));

        let body = |nested: Uuid| {
            format!(
                "<SceneObjectGroup><SceneObjectPart>\
                 <SculptTexture><UUID>{nested}</UUID></SculptTexture>\
                 </SceneObjectPart></SceneObjectGroup>"
            )
        };
        let bare = body(nested_under);
        // The cap is the bare XML's own length, so the padded body is over it
        // and the bare one is exactly at it.
        let cap = bare.len() as u64;
        let padded = format!("{}<Pad>{}</Pad>", body(nested_over), "p".repeat(20));
        let mut source = |queried: Uuid| match queried {
            x if x == over => Some(AssetData {
                type_code: OBJECT,
                data: padded.as_bytes().to_vec(),
            }),
            x if x == under => Some(AssetData {
                type_code: OBJECT,
                data: bare.as_bytes().to_vec(),
            }),
            _ => None,
        };
        gatherer.gather_all_at_cap(&mut source, cap);

        // The over-cap id is refused by the loop's fetch: not gathered, failed
        // and counted as an error, and the nested id its XML names is gathered
        // nowhere because the scan never ran.
        assert!(!gatherer.contains_gathered(over));
        assert!(gatherer.failed.contains(&over));
        assert!(!gatherer.contains_gathered(nested_over));
        // The under-cap id is gathered and its scan runs, and the queue drains.
        assert_eq!(
            gatherer.gathered(),
            &[(under, OBJECT), (nested_under, TEXTURE)][..],
            "{:?}",
            gatherer.gathered()
        );
        assert_eq!(gatherer.error_count(), 1);
        assert!(gatherer.complete());
    }

    /// The refusal itself, from the fetch and not from the helper: at a cap a
    /// test can reach, the real fetch loop — the one `request_assets` runs, and
    /// not a copy of it — answers `SaveError::SaveAssetBytes`. It is driven
    /// twice, once under the first body so its charge is the one that bites and
    /// once at it so the second body's charge is, because the two are separate
    /// iterations of the loop's one charge call and either one deleted would
    /// otherwise leave the bound unenforced by the loop. The production cap is
    /// 4 GiB and no test allocates one, which is why [`request_assets_at_cap`]
    /// takes the figure as a parameter.
    #[test]
    fn a_fetch_past_the_cap_is_refused_by_the_fetch() {
        let first = id(0xe4);
        let second = id(0xe5);
        let gathered = [(first, TEXTURE), (second, TEXTURE)];
        // Two different lengths, so a charge that added one body twice, or
        // only some of them, reads differently from one that added each.
        let mut source = |queried: Uuid| match queried {
            x if x == first => Some(AssetData {
                type_code: TEXTURE,
                data: vec![b'a'; 7],
            }),
            x if x == second => Some(AssetData {
                type_code: TEXTURE,
                data: vec![b'b'; 19],
            }),
            _ => None,
        };

        // Under the first body: its charge is the one that bites, and the
        // observed figure is the first body's own length.
        let error = request_assets_at_cap(&gathered, 0, &mut source, 6).unwrap_err();
        assert!(
            matches!(error, SaveError::SaveAssetBytes { observed } if observed == 7),
            "{error}"
        );
        assert!(error.to_string().contains(OAR_SAVE_ASSET_BYTES), "{error}");

        // At the first body: it passes, and the second body's charge bites, so
        // the loop's accumulation across iterations is witnessed too.
        let error = request_assets_at_cap(&gathered, 0, &mut source, 7).unwrap_err();
        assert!(
            matches!(error, SaveError::SaveAssetBytes { observed } if observed == 26),
            "{error}"
        );
        assert!(error.to_string().contains(OAR_SAVE_ASSET_BYTES), "{error}");
        // The refusals reached the readout and not only the error. Another test
        // of the same id may run beside this one, so this is a presence check
        // and the figures above are the exact ones.
        assert!(ferroan_diag::metrics().contains(OAR_SAVE_ASSET_BYTES));
    }

    /// The scan goes on past an escaped `<` whose header read fails, and the
    /// store in [`NodeCursor::next_node`]'s escaped-`<` branch is what lets it.
    ///
    /// A self-review finding proposed deleting that store: on the path that
    /// answers `Some`, the final `self.at = ed + 1` always wins and the
    /// branch's store is overwritten before any read, so the finding read the
    /// branch as inert and the `NodeCursor` doc and
    /// `D-Q679-the-asset-xml-escape-scan-diverges` as claiming a reproduction
    /// the code could not deliver. The `Some` path is only half of it. On the
    /// paths the function answers `None` from — no `>` after the `<`, or a
    /// header that is not valid UTF-8 — the function returns before that final
    /// store, the branch's store is the cursor it leaves behind, and a caller
    /// that keeps walking the cursor reads it: [`NodeCursor::xml_uuid_value`]
    /// answers `None` into a branch of
    /// [`UuidGatherer::record_scene_object_asset_uuids`] whose outer loop calls
    /// `next_node` again. This drives the production path — the id queued,
    /// `gather_all` draining it, the fetch answering an object asset whose
    /// `<CollisionSound>` element's read fails at a header that is not valid
    /// UTF-8, behind an escaped `<`, with a gatherable `<SculptTexture>` after
    /// it — and the nested id is gathered because the failed read left the
    /// cursor one past the escaped `<`. Deleting the branch empties the nested
    /// id out of the list, measured: the store is load-bearing on malformed
    /// input, which is the parting family the decision entry records, from
    /// Ferroan's side and without resting on the `osUTF8Slice` inference the
    /// entry declines to rely on.
    #[test]
    fn the_scan_goes_on_past_an_escaped_lt_after_a_failed_header() {
        let object = id(0xd6);
        let nested = id(0xd7);
        // `<CollisionSound>`, then an escaped `<` whose header text is the one
        // byte that is not valid UTF-8, then the gatherable element.
        let mut data = b"<CollisionSound>".to_vec();
        data.push(b'\\');
        data.push(b'<');
        data.push(0xff);
        data.push(b'>');
        data.extend_from_slice(
            format!("<SculptTexture><UUID>{nested}</UUID></SculptTexture>").as_bytes(),
        );

        let mut gatherer = UuidGatherer::new();
        gatherer.add_for_inspection(object);
        let mut source = |queried: Uuid| match queried {
            x if x == object => Some(AssetData {
                type_code: OBJECT,
                data: data.clone(),
            }),
            _ => None,
        };
        gatherer.gather_all(&mut source);

        // The object first, recorded with the type the fetch answered, then the
        // scan's find behind the failed header.
        assert_eq!(
            gatherer.gathered(),
            &[(object, OBJECT), (nested, TEXTURE)][..],
            "{:?}",
            gatherer.gathered()
        );
        assert_eq!(gatherer.error_count(), 0);
    }

    /// The region block's eight default ids are `RegionSettings`' four
    /// literals, spelled the same for the textures and the PBR materials
    /// (`RegionSettings.cs` 109–117).
    #[test]
    fn the_region_block_defaults_are_the_pins_literals() {
        let expected = [
            "b8d3965a-ad78-bf43-699b-bff8eca6c975",
            "abb783e6-3e93-26c0-248a-247666855da3",
            "179cdabd-398a-9b6b-1391-4dc333ba321f",
            "beb169c7-11ea-fff2-efe5-0f24dc881df2",
        ];
        for (index, literal) in expected.iter().enumerate() {
            assert_eq!(
                DEFAULT_TERRAIN_TEXTURES[index].to_string(),
                *literal,
                "DEFAULT_TERRAIN_TEXTURE_{}",
                index + 1
            );
            assert_eq!(
                DEFAULT_TERRAIN_PBRS[index].to_string(),
                *literal,
                "DEFAULT_TERRAIN_PBR_{}",
                index + 1
            );
        }
    }

    /// A region at every default adds nothing: the four textures and the four
    /// PBR ids equal their defaults, the scene holds no region environment and
    /// its parcels hold no environment and the zero `MediaID`. The gatherer
    /// stays empty and the block fetches nothing.
    #[test]
    fn a_default_region_adds_nothing() {
        let mut gatherer = UuidGatherer::new();
        let mut asked = Vec::new();
        let mut source = |queried: Uuid| {
            asked.push(queried);
            None
        };
        let region = RegionAssets {
            terrain_textures: DEFAULT_TERRAIN_TEXTURES,
            terrain_pbr: DEFAULT_TERRAIN_PBRS,
            region_environment: None,
            parcels: &[ParcelAssets {
                environment: None,
                media_id: Uuid::nil(),
            }],
        };
        gather_region_assets(&mut gatherer, &mut source, &region);
        assert!(gatherer.gathered().is_empty(), "{:?}", gatherer.gathered());
        assert!(asked.is_empty(), "{asked:?}");
    }

    /// `ArchiveOneRegion`'s block (`ArchiveWriteRequest.cs` 299–338) in the
    /// pin's order: the non-default textures are direct `Texture` writes in
    /// index order, the non-default PBR id is queued and the block's own
    /// `GatherAll` (326) is the one fetch — recorded with the type the asset
    /// service answered, so the member is named `_material.xml` and not by a
    /// guess — then the region environment's ids, then each parcel's
    /// environment and a non-zero `MediaID`, the zero id and the null parcel
    /// environment contributing nothing.
    #[test]
    fn the_region_block_adds_what_the_pin_adds_in_the_pins_order() {
        let texture1 = id(0x21);
        let pbr2 = id(0x22);
        let texture3 = id(0x23);
        let water_normal = id(0x31);
        let sky_bloom = id(0x33);
        let sky_halo = id(0x34);
        let sky_moon = id(0x35);
        let sky_rainbow = id(0x36);
        let sky_sun = id(0x32);
        let media = id(0x41);
        let zero = Uuid::nil();

        // The two environments through the store's own load path. The sky
        // frame carries every id, the cloud one the zero the gather skips;
        // the water frame the pin's two fields.
        let water = environment_with_frames(&[(
            "w",
            "water",
            &[("normal_map", water_normal), ("transparent_texture", zero)][..],
        )]);
        let sky = environment_with_frames(&[(
            "s",
            "sky",
            &[
                ("bloom_id", sky_bloom),
                ("cloud_id", zero),
                ("halo_id", sky_halo),
                ("moon_id", sky_moon),
                ("rainbow_id", sky_rainbow),
                ("sun_id", sky_sun),
            ][..],
        )]);

        let mut gatherer = UuidGatherer::new();
        let mut asked = Vec::new();
        let mut source = |queried: Uuid| {
            asked.push(queried);
            match queried {
                x if x == pbr2 => Some(AssetData {
                    type_code: OS_MATERIAL,
                    data: b"pbr-bytes".to_vec(),
                }),
                _ => None,
            }
        };
        let mut textures = DEFAULT_TERRAIN_TEXTURES;
        textures[0] = texture1;
        textures[2] = texture3;
        let mut pbr = DEFAULT_TERRAIN_PBRS;
        pbr[1] = pbr2;
        let region = RegionAssets {
            terrain_textures: textures,
            terrain_pbr: pbr,
            region_environment: Some(&water),
            parcels: &[
                ParcelAssets {
                    environment: Some(&sky),
                    media_id: media,
                },
                ParcelAssets {
                    environment: None,
                    media_id: Uuid::nil(),
                },
            ],
        };
        gather_region_assets(&mut gatherer, &mut source, &region);

        // The PBR id is the block's only fetch: the textures, the environments
        // and the MediaID are dictionary writes (303, 337) and the
        // environments' ids go through `Util.AddToGatheredIds`.
        assert_eq!(asked, vec![pbr2], "the block's own GatherAll fetch");
        assert_eq!(
            gatherer.gathered(),
            &[
                (texture1, TEXTURE),
                (texture3, TEXTURE),
                (pbr2, OS_MATERIAL),
                (water_normal, TEXTURE),
                (sky_bloom, TEXTURE),
                (sky_halo, TEXTURE),
                (sky_moon, TEXTURE),
                (sky_rainbow, TEXTURE),
                (sky_sun, TEXTURE),
                (media, TEXTURE),
            ][..],
            "{:?}",
            gatherer.gathered()
        );
        // The PBR member is named by the type the service answered.
        let (path, recognized) = asset_member_path(pbr2, OS_MATERIAL);
        assert!(recognized);
        assert_eq!(path, format!("assets/{pbr2}_material.xml"));
    }

    /// The water frames before the sky frames even when the document stores
    /// the sky frame first (`ViewerDaycycle.GatherAssets`, 377–388, walks
    /// `waterframes` before `skyframes`), and the pin's order kept where it is
    /// not the order a sorted collection would produce: the water id sorts
    /// after every sky id, and the gathered list holds the water id first.
    #[test]
    fn the_environment_gather_keeps_the_pins_order_not_a_sorted_one() {
        let water_normal = id(0xf1);
        let zero = Uuid::nil();
        // The sky frame is stored first and its ids sort below the water id;
        // the pin still gathers the water frame's id first.
        let environment = environment_with_frames(&[
            (
                "s",
                "sky",
                &[
                    ("bloom_id", id(0x13)),
                    ("cloud_id", id(0x14)),
                    ("halo_id", id(0x15)),
                    ("moon_id", id(0x16)),
                    ("rainbow_id", id(0x17)),
                    ("sun_id", id(0x12)),
                ][..],
            ),
            (
                "w",
                "water",
                &[("normal_map", water_normal), ("transparent_texture", zero)][..],
            ),
        ]);
        let mut gatherer = UuidGatherer::new();
        environment.gather_assets(&mut gatherer);
        assert_eq!(
            gatherer.gathered(),
            &[
                (water_normal, TEXTURE),
                (id(0x13), TEXTURE),
                (id(0x14), TEXTURE),
                (id(0x15), TEXTURE),
                (id(0x16), TEXTURE),
                (id(0x17), TEXTURE),
                (id(0x12), TEXTURE),
            ][..],
            "{:?}",
            gatherer.gathered()
        );
        // The sorted order would put the sky ids first; the recorded one does
        // not, so a gather that merged through a sorted collection reddens.
        let mut sorted = gatherer.gathered().to_vec();
        sorted.sort_by_key(|(id, _)| *id);
        assert_ne!(sorted, gatherer.gathered().to_vec());
    }

    /// `Util.AddToGatheredIds` (Util.cs 3704–3709) checks nothing but zero:
    /// the default sky frame's bloom id is a `UuidGatherer.ToSkip` literal and
    /// still lands, where [`UuidGatherer::add_gathered`] on the same id would
    /// refuse it. The default frame's sun id is the zero id and is skipped.
    #[test]
    fn the_environment_gather_does_not_consult_the_skip_list() {
        let bloom = uuid::uuid!("3c59f7fe-9dc8-47f9-8aaf-a9dd1fbc3bef");
        let cloud = uuid::uuid!("1dc1368f-e8fe-f02d-a08d-9d9f11c1af6b");
        let halo = uuid::uuid!("12149143-f599-91a7-77ac-b52a3c0f59cd");
        let moon = uuid::uuid!("ec4b9f0b-d008-45c6-96a4-01dd947ac621");
        let rainbow = uuid::uuid!("11b4c57c-56b3-04ed-1f82-2004363882e4");
        // A sky frame that sets no id: every field stays at its
        // `ViewerSky.cs` default, the sun default being the zero id.
        let environment = environment_with_frames(&[("s", "sky", &[][..])]);
        let mut gatherer = UuidGatherer::new();
        environment.gather_assets(&mut gatherer);
        assert_eq!(
            gatherer.gathered(),
            &[
                (bloom, TEXTURE),
                (cloud, TEXTURE),
                (halo, TEXTURE),
                (moon, TEXTURE),
                (rainbow, TEXTURE),
            ][..],
            "{:?}",
            gatherer.gathered()
        );
        // The same id through the gatherer's own checked write is refused —
        // the two writes differ, and the block uses the unchecked one.
        let mut checked = UuidGatherer::new();
        assert!(!checked.add_gathered(bloom, TEXTURE));
        assert!(checked.gathered().is_empty());
    }

    /// The direct write is the pin's dictionary assignment (303, 337): an id
    /// the gather already holds keeps its place and takes the new type, and an
    /// id the object walk queued is refused by `AddForInspection` once the
    /// direct write holds it (341–342), so the texture's type stands and the
    /// inspection never fetches.
    #[test]
    fn the_direct_write_replaces_in_place_and_blocks_the_inspection() {
        let texture1 = id(0x51);
        let held = id(0x52);
        let queued = id(0x53);

        let mut gatherer = UuidGatherer::new();
        gatherer.add_gathered(held, OBJECT);
        let mut asked = Vec::new();
        let mut source = |queried: Uuid| {
            asked.push(queried);
            match queried {
                x if x == queued => Some(AssetData {
                    type_code: TEXTURE,
                    data: b"pbr-bytes".to_vec(),
                }),
                _ => None,
            }
        };
        let mut textures = DEFAULT_TERRAIN_TEXTURES;
        textures[0] = texture1;
        textures[1] = held;
        let mut pbr = DEFAULT_TERRAIN_PBRS;
        pbr[0] = queued;
        pbr[1] = texture1;
        let region = RegionAssets {
            terrain_textures: textures,
            terrain_pbr: pbr,
            region_environment: None,
            parcels: &[],
        };
        gather_region_assets(&mut gatherer, &mut source, &region);

        // The held id keeps its place under the new type; the texture written
        // over a PBR id is the gatherer's texture, and the PBR queue holds
        // only the id nothing else wrote: `texture1` was direct-written at
        // index 0 before the inspection adds at 314–324 saw it, so
        // `AddForInspection` (341–342) refuses it and only `queued` is
        // fetched.
        assert_eq!(asked, vec![queued], "only the unheld PBR id is fetched");
        assert_eq!(
            gatherer.gathered(),
            &[(held, TEXTURE), (texture1, TEXTURE), (queued, TEXTURE)][..],
            "{:?}",
            gatherer.gathered()
        );
    }

    /// One frame of [`environment_with_frames`]: the frame's key, its `type`
    /// value and the field ids to render after it.
    type FrameSpec<'a> = (&'a str, &'a str, &'a [(&'a str, Uuid)]);

    /// One environment document with the given frames, read through the store's
    /// own `FromOSDString` path the parcel and region rows load through. Each
    /// frame is `{'type':<kind>, '<field>':u<uuid>...}` in the order given; the
    /// frames map keeps that order, which is the order the pin's day cycle
    /// stores the frames in.
    fn environment_with_frames(frames: &[FrameSpec<'_>]) -> ViewerEnvironment {
        let mut rendered = String::from("{'day_cycle':{'frames':{");
        for (index, (key, kind, fields)) in frames.iter().enumerate() {
            if index > 0 {
                rendered.push(',');
            }
            rendered.push('\'');
            rendered.push_str(key);
            rendered.push_str("':{'type':'");
            rendered.push_str(kind);
            rendered.push('\'');
            for &(field, value) in *fields {
                rendered.push(',');
                rendered.push('\'');
                rendered.push_str(field);
                rendered.push_str("':u");
                rendered.push_str(&value.to_string());
            }
            rendered.push('}');
        }
        rendered.push_str("},'name':'DayCycle'}}");
        let text = format!("<? llsd/notation ?>{rendered}");
        let body = crate::environment::deserialize_document(&text)
            .unwrap_or_else(|()| panic!("the document did not deserialize: {text}"));
        ViewerEnvironment::from_osd(&body)
            .unwrap_or_else(|()| panic!("the cell refused the document: {text}"))
    }
}
