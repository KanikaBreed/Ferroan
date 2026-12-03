// Copyright (c) 2026 Ferroan contributors
// SPDX-License-Identifier: GPL-3.0-or-later

using OpenMetaverse;
using OpenSim.Framework;
using OpenSim.Region.Framework.Scenes;

namespace Ferroan.PersistOracle;

/// <summary>
/// Supplies <see cref="LandData"/> and <see cref="ILandObject.RegionUUID"/> to
/// <c>SQLiteSimulationData.StoreLandObject</c>. <c>LandObject</c>'s constructor
/// subscribes to a scene frame even when the scene is null, so this row does
/// not construct one. The bitmap, area, owner and claim date are filled by the
/// caller the way <c>CreateDefaultParcel</c> fills them.
/// </summary>
sealed class FixtureLand : ILandObject
{
    public FixtureLand(LandData data, UUID region)
    {
        LandData = data;
        RegionUUID = region;
    }

    public LandData LandData { get; set; }
    public UUID RegionUUID { get; }
    public bool[,] LandBitmap { get; set; }
    public UUID GlobalID => LandData.GlobalID;
    public UUID FakeID => LandData.FakeID;
    public int LocalID => LandData.LocalID;
    public UUID OwnerID => LandData.OwnerID;
    public UUID GroupID => LandData.GroupID;
    public IPrimCounts PrimCounts { get; set; }
    public Vector2 StartPoint => Vector2.Zero;
    public Vector2 EndPoint => Vector2.Zero;
    public Vector2 CenterPoint => Vector2.Zero;

    public int GetParcelMaxPrimCount() => 0;
    public int GetSimulatorMaxPrimCount() => 0;
    public int GetPrimsFree() => 0;
    public Dictionary<UUID, int> GetLandObjectOwners() => new Dictionary<UUID, int>();
    public Vector2? GetNearestPoint(Vector3 pos) => null;
    public Vector2? GetNearestPointAlongDirection(Vector3 pos, Vector3 pdirection) => null;
    public bool ContainsPoint(int x, int y) => false;
    public ILandObject Copy() => new FixtureLand(LandData.Copy(), RegionUUID);
    public void SendLandUpdateToAvatarsOverMe() { }
    public void SendLandUpdateToAvatars() { }
    public void SendLandProperties(int sequence_id, bool snap_selection, int request_result, IClientAPI remote_client) { }
    public bool UpdateLandProperties(LandUpdateArgs args, IClientAPI remote_client, out bool snap_selection, out bool needOverlay)
    {
        snap_selection = false;
        needOverlay = false;
        return false;
    }
    public bool IsEitherBannedOrRestricted(UUID avatar) => false;
    public bool IsBannedFromLand(UUID avatar) => false;
    public bool CanBeOnThisLand(UUID avatar, float posHeight) => false;
    public bool IsRestrictedFromLand(UUID avatar) => false;
    public bool IsInLandAccessList(UUID avatar) => false;
    public void SendLandUpdateToClient(IClientAPI remote_client) { }
    public void SendLandUpdateToClient(bool snap_selection, IClientAPI remote_client) { }
    public List<LandAccessEntry> CreateAccessListArrayByFlag(AccessList flag) => new List<LandAccessEntry>();
    public void SendAccessList(UUID agentID, UUID sessionID, uint flags, int sequenceID, IClientAPI remote_client) { }
    public void UpdateAccessList(uint flags, UUID transationID, List<LandAccessEntry> entries) { }
    public void UpdateLandBitmapByteArray() { }
    public void SetLandBitmapFromByteArray() { }
    public bool[,] GetLandBitmap() => LandBitmap;
    public void ForceUpdateLandInfo() { }
    public void SetLandBitmap(bool[,] bitmap) => LandBitmap = bitmap;
    public bool[,] BasicFullRegionLandBitmap() => null;
    public bool[,] GetSquareLandBitmap(int start_x, int start_y, int end_x, int end_y, bool set_value = true) => null;
    public bool[,] ModifyLandBitmapSquare(bool[,] land_bitmap, int start_x, int start_y, int end_x, int end_y, bool set_value) => null;
    public bool[,] MergeLandBitmaps(bool[,] bitmap_base, bool[,] bitmap_add) => null;
    public bool[,] RemapLandBitmap(bool[,] bitmap_base, Vector2 displacement, float rotationDegrees, Vector2 boundingOrigin, Vector2 boundingSize, Vector2 regionSize, out bool isEmptyNow)
    {
        isEmptyNow = false;
        return null;
    }
    public bool[,] RemoveFromLandBitmap(bool[,] bitmap_base, bool[,] bitmap_new, out bool isEmptyNow)
    {
        isEmptyNow = false;
        return null;
    }
    public byte[] ConvertLandBitmapToBytes() => LandData.Bitmap;
    public bool[,] ConvertBytesToLandBitmap(bool overrideRegionSize = false) => null;
    public bool IsLandBitmapEmpty(bool[,] landBitmap) => false;
    public void DebugLandBitmap(bool[,] landBitmap) { }
    public void SendForceObjectSelect(int local_id, int request_type, List<UUID> returnIDs, IClientAPI remote_client) { }
    public void SendLandObjectOwners(IClientAPI remote_client) { }
    public void ReturnLandObjects(uint type, UUID[] owners, UUID[] tasks, IClientAPI remote_client) { }
    public void ResetOverMeRecord() { }
    public void UpdateLandSold(UUID avatarID, UUID groupID, bool groupOwned, uint AuctionID, int claimprice, int area) { }
    public void DeedToGroup(UUID groupID) { }
    public void SetParcelObjectMaxOverride(overrideParcelMaxPrimCountDelegate overrideDel) { }
    public void SetSimulatorObjectMaxOverride(overrideSimulatorMaxPrimCountDelegate overrideDel) { }
    public void StoreEnvironment(ViewerEnvironment VEnv) { }
    public void SetMediaUrl(string url) { }
    public void SetMusicUrl(string url) { }
    public string GetMusicUrl() => LandData.MusicURL;
    public void Clear() { }
    public ISceneObject[] GetSceneObjectGroups() => System.Array.Empty<ISceneObject>();
}
