// Copyright (c) 2026 Ferroan contributors
// SPDX-License-Identifier: MIT

// Money oracle for Q614, Q615 and Q708: which money module, the economy
// data, the balance, and the pay price reply.
// Q708 extends it with the upload cap's money path: the charge the offer
// reads, the covered answers both upload stages run, and the charge the
// inventory applies once the bytes are stored.
//
// Compiles the pinned SampleMoneyModule as a single file and runs it against
// the pin's own LLClientView, LLUDPServer and LLUDPClient on .NET 10.0.14.
// It records what a shipped region puts on the wire — the EconomyData answer,
// the MoneyBalanceReply for a matching balance request and the alert for a
// mismatched one, and the PayPriceReply a RequestPayPrice earns from the
// root part's PayPrice (Q615) — plus the module's configuration verdicts from
// the same Nini reads the Rust [Economy] resolver reproduces, the packet
// identities and id-validation the UDP gate enforces, and the charge guards
// of the upload and group-create call sites it cross-reads.
// The upload cap's flow
// (BunchOfCaps.cs and Scene.Inventory.cs) is asserted line by line rather
// than driven: the cap needs the whole listener, scene and asset stack, so
// the oracle reads those two files' money lines ordinally and records the
// module's own answers to the calls the cap makes through them. The two
// money refusals' field sets are pinned the same way: the
// `LLSDAssetUploadComplete` and `LLSDAssetUploadResponse` class
// declarations their replies ride, the offer refusal's span and
// `uploaderCaps`' refusal shape.
//
// It writes fixtures/money/. Ordinary `cargo xtask check` does not run it.
// See README.md.

using System.Diagnostics;
using System.Globalization;
using System.Net;
using System.Net.Sockets;
using System.Reflection;
using System.Runtime.CompilerServices;
using System.Runtime.InteropServices;
using System.Security.Cryptography;
using System.Text;
using System.Threading;
using Nini.Config;
using OpenMetaverse;
using OpenMetaverse.Packets;
using OpenSim.Framework;
using OpenSim.Region.ClientStack.LindenUDP;
using OpenSim.Region.Framework.Scenes;
using OpenSim.Region.OptionalModules.World.MoneyModule;
using RegionInfo = OpenSim.Framework.RegionInfo;
using TokenBucket = OpenSim.Region.ClientStack.LindenUDP.TokenBucket;

static class MoneyOracle
{
    static int Main(string[] args)
    {
        string wantPin = ReferencePins.Revision("OpenSim-Tranquillity");

        string description = RuntimeInformation.FrameworkDescription;
        if (!description.Contains("10.0.14", StringComparison.Ordinal))
        {
            Console.Error.WriteLine("runtime " + description);
            return 1;
        }
        CultureInfo.CurrentCulture = CultureInfo.GetCultureInfo("en-US");
        if (args.Length != 1)
        {
            Console.Error.WriteLine("usage: MoneyOracle <output-directory>");
            return 1;
        }

        string built = Assembly.GetExecutingAssembly()
            .GetCustomAttributes<AssemblyMetadataAttribute>()
            .FirstOrDefault(attribute => attribute.Key == "FerroanRef")?.Value;
        string fromEnv = Environment.GetEnvironmentVariable("FERROAN_REF");
        if (!string.IsNullOrEmpty(fromEnv) && built != fromEnv)
        {
            Console.Error.WriteLine("reference root mismatch");
            return 1;
        }
        if (string.IsNullOrEmpty(built) || !Path.IsPathFullyQualified(built))
        {
            Console.Error.WriteLine("the sender assembly requires an absolute reference root");
            return 1;
        }
        string root = built;
        string checkout = Path.Combine(root, "OpenSim-Tranquillity");
        if (Git(checkout, "rev-parse", "HEAD") != wantPin)
        {
            Console.Error.WriteLine("pin mismatch");
            return 1;
        }
        if (Git(checkout, "status", "--porcelain").Length != 0)
        {
            Console.Error.WriteLine("checkout is dirty");
            return 1;
        }

        // The stack the fixtures record: the runtime, and the two packages
        // whose serializers and packet classes write the bytes below.
        string nini = typeof(XmlConfigSource).Assembly.GetName().Version?.ToString() ?? "?";
        if (nini != "0.9.2.16")
        {
            Console.Error.WriteLine("nini " + nini + "; the fixture records 0.9.2.16");
            return 1;
        }
        string openmetaverse = typeof(MoneyBalanceReplyPacket).Assembly.GetName().Version?.ToString() ?? "?";

        // The pinned sources this oracle runs against. Every line it relies
        // on is asserted here, so a pin move that changes one of them stops
        // the oracle instead of silently re-recording.
        string moduleText = File.ReadAllText(Path.Combine(
            checkout, "Source/OpenSim.Region.OptionalModules/World/MoneyModule/SampleMoneyModule.cs"));
        string viewText = File.ReadAllText(Path.Combine(
            checkout, "Source/OpenSim.Region.ClientStack.LindenUDP/LLClientView.cs"));
        string serverText = File.ReadAllText(Path.Combine(
            checkout, "Source/OpenSim.Region.ClientStack.LindenUDP/LLUDPServer.cs"));
        string uploadText = File.ReadAllText(Path.Combine(
            checkout, "Source/OpenSim.Region.CoreModules/Agent/AssetTransaction/AssetTransactionModule.cs"));
        string bunchText = File.ReadAllText(Path.Combine(
            checkout, "Source/OpenSim.Region.ClientStack.LindenCaps/BunchOfCaps/BunchOfCaps.cs"));
        string completeText = File.ReadAllText(Path.Combine(
            checkout, "Source/OpenSim.Capabilities/LLSDAssetUploadComplete.cs"));
        string responseText = File.ReadAllText(Path.Combine(
            checkout, "Source/OpenSim.Capabilities/LLSDAssetUploadResponse.cs"));
        string inventoryText = File.ReadAllText(Path.Combine(
            checkout, "Source/OpenSim.Region.Framework/Scenes/Scene.Inventory.cs"));
        string groupsText = File.ReadAllText(Path.Combine(
            checkout, "Addons/OpenSim.Addons.Groups/GroupsModule.cs"));
        string iniText = File.ReadAllText(Path.Combine(
            checkout, "Source/OpenSim.Server.RegionServer/AppData/RegionServerDefaults.ini"));
        string partText = File.ReadAllText(Path.Combine(
            checkout, "Source/OpenSim.Region.Framework/Scenes/SceneObjectPart.cs"));
        string graphText = File.ReadAllText(Path.Combine(
            checkout, "Source/OpenSim.Region.Framework/Scenes/SceneGraph.cs"));

        Require(moduleText, "public string Name", 200, "return \"BetaGridLikeMoneyModule\";");
        Require(moduleText, "var mmodule = economyConfig?.GetString(\"economymodule\", \"\");", 0, null);
        Require(moduleText, "mmodule = economyConfig?.GetString(\"EconomyModule\", \"\");", 0, null);
        Require(moduleText, "if (!string.IsNullOrEmpty(mmodule) && mmodule != Name)", 0, null);
        Require(moduleText, "m_enabled = false;", 0, null);
        Require(moduleText, "PricePublicObjectDecay = economyConfig.GetInt(\"PricePublicObjectDecay\", 4);", 0, null);
        Require(moduleText, "PriceGroupCreate = economyConfig.GetInt(\"PriceGroupCreate\", -1);", 0, null);
        Require(moduleText, "m_sellEnabled = economyConfig.GetBoolean(\"SellEnabled\", true);", 0, null);
        Require(moduleText, "private int ObjectCount = 0;", 0, null);
        Require(moduleText, "client.AgentId == agentID && client.SessionId == SessionID", 0, null);
        Require(moduleText, "client.SendAlertMessage(\"Unable to send your money balance to you!\");", 0, null);
        Require(moduleText,
            "client.SendMoneyBalance(TransactionID, true, Array.Empty<byte>(), returnfunds, 0, UUID.Zero, false, UUID.Zero, false, 0, String.Empty);",
            0, null);
        Require(moduleText, "Scene s = (Scene)user.Scene;", 0, null);
        Require(moduleText,
            "user.SendEconomyData(EnergyEfficiency, s.RegionInfo.ObjectCapacity, ObjectCount, PriceEnergyUnit, PriceGroupCreate,",
            0, null);
        Require(moduleText, "client.OnEconomyDataRequest += EconomyDataRequestHandler;", 0, null);
        Require(moduleText, "client.OnMoneyBalanceRequest += SendMoneyBalance;", 0, null);
        Require(moduleText, "public void AddRegion(Scene scene)", 400, "if (m_enabled)");
        Require(Member(moduleText, "public int UploadCharge"), "get { return 0; }", 0, null);
        Require(Member(moduleText, "public int GroupCreationCharge"), "get { return 0; }", 0, null);
        Require(Member(moduleText, "private int GetFundsForAgentID(UUID AgentID)"), "return returnfunds;", 0, null);
        Require(Member(moduleText, "private bool doMoneyTransfer(UUID Sender, UUID Receiver, int amount, int transactiontype, string description)"), "return true;", 0, null);
        Require(Member(moduleText, "public int GetBalance(UUID agentID)"), "return 0;", 0, null);
        Require(Member(moduleText, "public bool UploadCovered(UUID agentID, int amount)"), "return true;", 0, null);
        Require(Member(moduleText, "public bool AmountCovered(UUID agentID, int amount)"), "return true;", 0, null);

        Require(viewText, "money.MoneyData.AgentID = m_agentId;", 0, null);
        Require(viewText, "money.TransactionInfo.ItemDescription = Util.StringToBytes256(item);", 0, null);
        Require(viewText, "OutPacket(money, ThrottleOutPacketType.Task);", 0, null);
        Require(viewText, "economyData.Header.Reliable = true;", 0, null);
        Require(viewText, "OutPacket(economyData, ThrottleOutPacketType.Task);", 0, null);
        Require(Member(viewText, "public void SendAlertMessage(string message)"), "alertPack.AlertData.Message = Util.StringToBytes256(message);", 0, null);
        Require(Member(viewText, "public void SendAlertMessage(string message)"), "OutPacket(alertPack, ThrottleOutPacketType.Task);", 0, null);

        // Q615: the pay price path. The subscription (302), the handler's
        // two null returns and the root part's price (667–680), the
        // root-presence search (615–627), the handler table entry (8649)
        // and the event fire (11440), the all-zero guard and the packet
        // write (2339–2371), the five-value field initial
        // (SceneObjectPart.cs 237) and the full-id lookup's deleted-group
        // filter (SceneGraph.cs 1316–1334).
        Require(moduleText, "client.OnRequestPayPrice += requestPayPrice;", 0, null);
        string requestPayPrice = Member(moduleText, "public void requestPayPrice");
        Require(requestPayPrice, "Scene scene = LocateSceneClientIn(client.AgentId);", 0, null);
        Require(requestPayPrice, "if (scene == null)", 0, null);
        Require(requestPayPrice, "SceneObjectPart task = scene.GetSceneObjectPart(objectID);", 0, null);
        Require(requestPayPrice, "if (task == null)", 0, null);
        Require(requestPayPrice, "SceneObjectGroup group = task.ParentGroup;", 0, null);
        Require(requestPayPrice, "SceneObjectPart root = group.RootPart;", 0, null);
        Require(requestPayPrice, "client.SendPayPrice(objectID, root.PayPrice);", 0, null);
        string locateSceneClientIn = Member(moduleText, "private Scene LocateSceneClientIn");
        Require(locateSceneClientIn, "ScenePresence tPresence = _scene.GetScenePresence(AgentId);", 0, null);
        Require(locateSceneClientIn, "if (tPresence != null && !tPresence.IsDeleted && !tPresence.IsChildAgent)", 0, null);
        Require(viewText, "{ PacketType.RequestPayPrice, new(HandleRequestPayPrice, true) },", 0, null);
        Require(viewText, "c.OnRequestPayPrice?.Invoke(c, requestPayPricePacket.ObjectData.ObjectID);", 0, null);
        string sendPayPrice = Member(viewText, "public void SendPayPrice");
        Require(sendPayPrice, "if (payPrice[0] == 0 &&", 0, null);
        Require(sendPayPrice, "payPrice[4] == 0)", 0, null);
        Require(sendPayPrice, "payPriceReply.ObjectData.ObjectID = objectID;", 0, null);
        Require(sendPayPrice, "payPriceReply.ObjectData.DefaultPayPrice = payPrice[0];", 0, null);
        Require(sendPayPrice, "PayButton = payPrice[1]", 0, null);
        Require(sendPayPrice, "PayButton = payPrice[2]", 0, null);
        Require(sendPayPrice, "PayButton = payPrice[3]", 0, null);
        Require(sendPayPrice, "PayButton = payPrice[4]", 0, null);
        Require(sendPayPrice, "OutPacket(payPriceReply, ThrottleOutPacketType.Task);", 0, null);
        Require(partText, "public int[] PayPrice = { -2, -2, -2, -2, -2 };", 0, null);
        Require(graphText, "m_scenePartsByID.TryGetValue(fullID, out SceneObjectPart sop) &&", 0, null);
        Require(graphText, "sop.ParentGroup is not null && !sop.ParentGroup.IsDeleted ? sop : null;", 0, null);

        Require(serverText, "if(packet.NeedValidateIDs)", 0, null);
        Require(serverText, "if(!packet.ValidIDs(lclient.m_sessionId, lclient.m_agentId))", 0, null);

        Require(uploadText, "if (!mm.UploadCovered(remoteClient.AgentId, mm.UploadCharge))", 0, null);
        Require(groupsText, "if (!money.AmountCovered(remoteClient.AgentId, money.GroupCreationCharge)) {", 0, null);

        // Q708: the upload cap's money path, line by line. The offer reads
        // the registered module's charge (510–514), prices every non-mesh
        // type at it (543) and writes it to the response (634); a priced
        // upload the module does not cover is refused at the offer (570,
        // with 573's spelling and the response class's field set) and again
        // at the completion (692, with 694's spelling and the
        // `LLSDAssetUploadComplete` field set `uploaderCaps` serialises);
        // the completion's call into the inventory is
        // `AddUploadedInventoryItem`, whose money act is `ApplyUploadCharge`
        // with the upload's cost and the text "Asset upload"
        // (Scene.Inventory.cs 591), before the item is added (593) — an
        // order asserted below by the two lines' positions in the member.
        // The money block runs for five asset spellings only (479–483), and
        // every other type leaves the cost at its 0 initialiser (468) — the
        // gate the Rust priced read mirrors. Pin it as a whole: the span
        // from the gate's `if` to its block brace holds exactly the five
        // comparisons, each spelling present, and the initialiser precedes
        // the gate, so a pin that adds or drops a spelling, or moves the
        // initialiser, stops the oracle.
        string offerMember = Member(bunchText, "public LLSDAssetUploadResponse NewAgentInventoryRequest");
        int costInitAt = offerMember.IndexOf("int cost = 0;", StringComparison.Ordinal);
        int typeGateAt = offerMember.IndexOf("if (llsdRequest.asset_type ==", StringComparison.Ordinal);
        int gateBraceAt = typeGateAt < 0 ? -1 : offerMember.IndexOf('{', typeGateAt);
        if (costInitAt < 0 || costInitAt > typeGateAt || gateBraceAt <= typeGateAt)
        {
            Console.Error.WriteLine("the priced upload gate or its cost initialiser moved");
            return 1;
        }
        string typeGate = offerMember.Substring(typeGateAt, gateBraceAt - typeGateAt);
        int comparisons = 0;
        for (int at = typeGate.IndexOf("llsdRequest.asset_type ==", StringComparison.Ordinal);
             at >= 0;
             at = typeGate.IndexOf("llsdRequest.asset_type ==", at + 1, StringComparison.Ordinal))
        {
            comparisons++;
        }
        if (comparisons != 5
            || !typeGate.Contains("== \"texture\"", StringComparison.Ordinal)
            || !typeGate.Contains("== \"animation\"", StringComparison.Ordinal)
            || !typeGate.Contains("== \"animatn\"", StringComparison.Ordinal)
            || !typeGate.Contains("== \"mesh\"", StringComparison.Ordinal)
            || !typeGate.Contains("== \"sound\")", StringComparison.Ordinal))
        {
            Console.Error.WriteLine("the priced upload type set is no longer the five spellings");
            return 1;
        }
        // The money reads sit inside the gate's body, not beside it: the
        // bound is the body's matching close brace — the naive count is the
        // member extractor's own, and no string literal in the span holds a
        // brace — and the registered-module read (510), the base-cost
        // initialiser (512) and the charge read (514) must fall inside it,
        // in that order. The containment is what the Rust priced gate
        // mirrors and the found entry claims; a pin that moved the reads
        // out of the gate stops the oracle.
        int depth = 0;
        int bodyEndAt = -1;
        for (int i = gateBraceAt; i < offerMember.Length; i++)
        {
            if (offerMember[i] == '{')
            {
                depth++;
            }
            else if (offerMember[i] == '}' && --depth == 0)
            {
                bodyEndAt = i;
                break;
            }
        }
        int moduleReadAt = offerMember.IndexOf(
            "IMoneyModule mm = m_Scene.RequestModuleInterface<IMoneyModule>();",
            StringComparison.Ordinal);
        int baseCostInitAt = offerMember.IndexOf("int baseCost = 0;", StringComparison.Ordinal);
        int chargeReadAt = offerMember.IndexOf("baseCost = mm.UploadCharge;", StringComparison.Ordinal);
        if (bodyEndAt <= gateBraceAt
            || moduleReadAt <= gateBraceAt || moduleReadAt >= bodyEndAt
            || baseCostInitAt <= moduleReadAt || baseCostInitAt >= bodyEndAt
            || chargeReadAt <= baseCostInitAt || chargeReadAt >= bodyEndAt)
        {
            Console.Error.WriteLine("the priced upload gate no longer contains the money reads in order");
            return 1;
        }
        Require(bunchText, "AddNewInventoryItem = m_Scene.AddUploadedInventoryItem;", 0, null);
        Require(bunchText, "int baseCost = 0;", 0, null);
        Require(bunchText, "baseCost = mm.UploadCharge;", 0, null);
        Require(bunchText, "cost = baseCost;", 0, null);
        Require(bunchText, "if (cost > 0 && mm != null)", 0, null);
        Require(bunchText, "if (!mm.UploadCovered(client.AgentId, (int)cost))", 0, null);
        Require(bunchText, "resperror.message = \"Insuficient funds\";", 0, null);
        Require(bunchText, "uploadResponse.upload_price = (int)cost;", 0, null);
        Require(bunchText, "if (!mm.UploadCovered(m_HostCapsObj.AgentID, (int)cost))", 0, null);
        Require(bunchText, "error = \"Insufficient funds.\";", 0, null);
        // The completion's recheck is ungated: the null-module test is its
        // only gate, no cost gate sits between the module read and the
        // check, the refusal follows the check, and the whole recheck
        // precedes the type mapping — the structure the Rust completion
        // test encodes (a mesh POST at the carried 0 cost is a funds
        // refusal, not mesh processing), asserted by positions in
        // `UploadCompleteHandler` the way the charge-before-add pair is,
        // so a pin that gates or reorders it stops the oracle.
        string recheckMember = Member(bunchText, "public void UploadCompleteHandler");
        int readAt = recheckMember.IndexOf(
            "IMoneyModule mm = m_Scene.RequestModuleInterface<IMoneyModule>();",
            StringComparison.Ordinal);
        int nullGateAt = recheckMember.IndexOf("if (mm != null)", StringComparison.Ordinal);
        int coveredAt = recheckMember.IndexOf(
            "if (!mm.UploadCovered(m_HostCapsObj.AgentID, (int)cost))",
            StringComparison.Ordinal);
        int refusalAt = recheckMember.IndexOf(
            "error = \"Insufficient funds.\";", StringComparison.Ordinal);
        int mappingAt = recheckMember.IndexOf("if (inventoryType ==", StringComparison.Ordinal);
        int costGateAt = readAt >= 0 && coveredAt > readAt
            ? recheckMember.IndexOf("cost > 0", readAt, coveredAt - readAt, StringComparison.Ordinal)
            : -1;
        if (readAt < 0 || nullGateAt <= readAt || coveredAt <= nullGateAt || refusalAt <= coveredAt
            || mappingAt <= refusalAt || costGateAt >= 0)
        {
            Console.Error.WriteLine(
                "UploadCompleteHandler no longer rechecks ungated, refusing before the type mapping");
            return 1;
        }
        Require(bunchText, "AddNewInventoryItem(m_HostCapsObj.AgentID, item, (uint)cost);", 0, null);
        // The two money refusals answer the pin's LLSD classes, and
        // `SerializeOSDType` writes every non-null public field, so the
        // class declarations are the field sets the refusals carry: the
        // completion class keeps `new_asset` "" and `new_inventory_item`
        // UUID.Zero unless the success path writes them (2511–2512), and
        // always carries the three masks and `inventory_item_flags`; the
        // response class keeps `upload_price` 0 unless the success path
        // writes the cost (634), which neither refusal reaches. Pin the
        // declarations, the offer refusal's span and `uploaderCaps`'
        // refusal shape, so a pin move that changes any of them stops the
        // oracle.
        Require(completeText, "public string new_asset = String.Empty;", 0, null);
        Require(completeText, "public UUID new_inventory_item = UUID.Zero;", 0, null);
        Require(completeText, "public string state = String.Empty;", 0, null);
        Require(completeText, "public LLSDAssetUploadError error = null;", 0, null);
        Require(completeText, "public int new_next_owner_mask = 0;", 0, null);
        Require(completeText, "public int new_group_mask = 0;", 0, null);
        Require(completeText, "public int new_everyone_mask = 0;", 0, null);
        Require(completeText, "public int inventory_item_flags = 0;", 0, null);
        Require(responseText, "public string uploader = String.Empty;", 0, null);
        Require(responseText, "public string state = String.Empty;", 0, null);
        Require(responseText, "public int upload_price = 0;", 0, null);
        Require(responseText, "public LLSDAssetUploadResponseData data = null;", 0, null);
        Require(responseText, "public LLSDAssetUploadError error = null;", 0, null);
        Require(responseText, "public string message = String.Empty;", 0, null);
        Require(responseText, "public UUID identifier = UUID.Zero;", 0, null);
        // The offer's funds refusal (572–579) builds the error map and a
        // fresh response — uploader "", state "error", the error, identifier
        // UUID.Zero — and never writes `upload_price`, so the refusal rides
        // the class default 0; asserted over the span from the spelling to
        // the return, the way the type gate is.
        int fundsRefusalAt = offerMember.IndexOf(
            "resperror.message = \"Insuficient funds\";", StringComparison.Ordinal);
        int fundsReturnAt = fundsRefusalAt < 0
            ? -1
            : offerMember.IndexOf("return errorResponse;", fundsRefusalAt, StringComparison.Ordinal);
        if (fundsRefusalAt < 0 || fundsReturnAt <= fundsRefusalAt)
        {
            Console.Error.WriteLine("the offer's funds refusal no longer returns an error response");
            return 1;
        }
        string fundsRefusal = offerMember.Substring(fundsRefusalAt, fundsReturnAt - fundsRefusalAt);
        if (!fundsRefusal.Contains("resperror.identifier = UUID.Zero;", StringComparison.Ordinal)
            || !fundsRefusal.Contains("errorResponse.uploader = \"\";", StringComparison.Ordinal)
            || !fundsRefusal.Contains("errorResponse.state = \"error\";", StringComparison.Ordinal)
            || !fundsRefusal.Contains("errorResponse.error = resperror;", StringComparison.Ordinal)
            || fundsRefusal.Contains("upload_price", StringComparison.Ordinal))
        {
            Console.Error.WriteLine(
                "the offer's funds refusal no longer carries the default-priced error response");
            return 1;
        }
        // The completion's refusal is `uploaderCaps` serialising the
        // `LLSDAssetUploadComplete` after the handler returned: the three
        // masks the constructor stored from the request (2457–2459) are
        // written at 2505–2507, the success branch alone writes the two ids
        // (2511–2512) and its state, and the failure branch writes the
        // error with the item id as its identifier and `state` "failed"
        // (2527–2532) before the serialisation (2535). The positions are
        // searched after the timer stop (2483): the commented block at
        // 2476–2482 holds the success branch's own lines verbatim, and an
        // unanchored search would find those first. Asserted by positions,
        // so a pin that writes the ids on the refusal path or reorders the
        // branches stops the oracle.
        string uploaderCapsMember = Member(bunchText, "public string uploaderCaps");
        int capsAnchorAt = uploaderCapsMember.IndexOf("m_timeoutTimer.Stop();", StringComparison.Ordinal);
        int FindInCaps(string needle)
        {
            return capsAnchorAt < 0
                ? -1
                : uploaderCapsMember.IndexOf(needle, capsAnchorAt, StringComparison.Ordinal);
        }
        int masksNextAt = FindInCaps("uploadComplete.new_next_owner_mask = m_nextOwnerMask;");
        int masksGroupAt = FindInCaps("uploadComplete.new_group_mask = m_groupMask;");
        int masksEveryoneAt = FindInCaps("uploadComplete.new_everyone_mask = m_everyoneMask;");
        int successGateAt = FindInCaps("if (m_error == String.Empty)");
        int assetIdAt = FindInCaps("uploadComplete.new_asset = newAssetID.ToString();");
        int itemIdAt = FindInCaps("uploadComplete.new_inventory_item = inv;");
        int completeStateAt = FindInCaps("uploadComplete.state = \"complete\";");
        int failMsgAt = FindInCaps("resperror.message = m_error;");
        // The failure branch's needles are searched on from the previous
        // one: the success branch's test-upload path (2517–2521) writes the
        // same `error` and `identifier` lines, and only the search start
        // tells the two branches apart.
        int failIdentAt = failMsgAt < 0
            ? -1
            : uploaderCapsMember.IndexOf(
                "resperror.identifier = inv;", failMsgAt, StringComparison.Ordinal);
        int failErrAt = failIdentAt < 0
            ? -1
            : uploaderCapsMember.IndexOf(
                "uploadComplete.error = resperror;", failIdentAt, StringComparison.Ordinal);
        int failStateAt = failErrAt < 0
            ? -1
            : uploaderCapsMember.IndexOf(
                "uploadComplete.state = \"failed\";", failErrAt, StringComparison.Ordinal);
        int serializeAt = failStateAt < 0
            ? -1
            : uploaderCapsMember.IndexOf(
                "SerialiseLLSDReply(uploadComplete)", failStateAt, StringComparison.Ordinal);
        if (masksNextAt < 0 || masksGroupAt <= masksNextAt || masksEveryoneAt <= masksGroupAt
            || successGateAt <= masksEveryoneAt || assetIdAt <= successGateAt
            || itemIdAt <= assetIdAt || completeStateAt <= itemIdAt || failMsgAt <= completeStateAt
            || failIdentAt <= failMsgAt || failErrAt <= failIdentAt || failStateAt <= failErrAt
            || serializeAt <= failStateAt)
        {
            Console.Error.WriteLine(
                "uploaderCaps no longer writes the ids on the success branch alone and the refusal last");
            return 1;
        }
        Require(bunchText, "UUID inv = inventoryItemID;", 0, null);
        Require(bunchText, "m_nextOwnerMask = nextOwnerMask;", 0, null);
        Require(bunchText, "m_groupMask = groupMask;", 0, null);
        Require(bunchText, "m_everyoneMask = everyoneMask;", 0, null);
        string uploadMember = Member(inventoryText,
            "public void AddUploadedInventoryItem(UUID agentID, InventoryItemBase item, uint cost)");
        Require(uploadMember, "money?.ApplyUploadCharge(agentID, (int)cost, \"Asset upload\");", 0, null);
        Require(uploadMember, "AddInventoryItem(item);", 0, null);
        // The row closes on the charge being the call that follows, so the
        // order is asserted, not only the two lines' presence: a pin that
        // reorders them stops the oracle the way a removed line does.
        int chargeAt = uploadMember.IndexOf(
            "money?.ApplyUploadCharge(agentID, (int)cost, \"Asset upload\");",
            StringComparison.Ordinal);
        int addAt = uploadMember.IndexOf("AddInventoryItem(item);", StringComparison.Ordinal);
        if (chargeAt < 0 || addAt < 0 || chargeAt >= addAt)
        {
            Console.Error.WriteLine("AddUploadedInventoryItem no longer applies the charge before the add");
            return 1;
        }
        // The shipped module's `ApplyUploadCharge` (208–210) is empty: the
        // charge the cap applies moves nothing. The variant loop below
        // calls it and records that it returned and left the balance.
        string applyMember = Member(moduleText,
            "public void ApplyUploadCharge(UUID agentID, int amount, string text)");
        int applyOpen = applyMember.IndexOf('{');
        string applyBody = applyMember.Substring(applyOpen + 1, applyMember.Length - applyOpen - 2).Trim();
        if (applyBody.Length != 0)
        {
            Console.Error.WriteLine("ApplyUploadCharge is no longer empty");
            return 1;
        }

        // The shipped `[Economy]` section, verbatim: every key commented out,
        // so the module's own defaults are what a stock region advertises.
        // TB218: the group-create comment says the default is 0 while the
        // code sends -1.
        string shipped = IniSection(iniText, "Economy");
        Require(shipped, "[Economy]", 0, null);
        Require(shipped, "; economymodule = BetaGridLikeMoneyModule", 0, null);
        Require(shipped, ";; Money Unit fee to create groups.  Default is 0.", 0, null);
        Require(shipped, ";PriceGroupCreate = 0", 0, null);
        Require(shipped, ";PriceUpload = 0", 0, null);
        Require(shipped, ";PricePublicObjectDecay = 0", 0, null);
        Require(shipped, "; SellEnabled = true", 0, null);

        // The distinctive ids every capture and the Rust circuit tests share:
        // the circuit's own session is `Uuid::from_u128(2)`, so the reply the
        // Rust side rebuilds is the reply below byte for byte.
        UUID agent = new("11111111111111111111111111111111");
        UUID session = new("00000000000000000000000000000002");
        UUID transaction = new("33333333333333333333333333333333");
        UUID other = new("99999999999999999999999999999999");

        // The packet identities and id validation the wire gate enforces,
        // read from the loaded OpenMetaverse assembly. MoneyBalanceRequest is
        // the one packet in this row whose ids the UDP server validates
        // before a handler ever sees it (LLUDPServer.cs 1327-1330); the
        // module's mismatch alert is the second layer, unreachable from the
        // wire.
        var requestProbe = new MoneyBalanceRequestPacket();
        if (!requestProbe.NeedValidateIDs)
        {
            Console.Error.WriteLine("MoneyBalanceRequest stopped validating ids");
            return 1;
        }
        requestProbe.AgentData.AgentID = agent;
        requestProbe.AgentData.SessionID = session;
        string validBoth = Bool(requestProbe.ValidIDs(session, agent));
        string validAgent = Bool(requestProbe.ValidIDs(session, other));
        string validSession = Bool(requestProbe.ValidIDs(agent, agent));
        if (validBoth != "true" || validAgent != "false" || validSession != "false")
        {
            Console.Error.WriteLine($"ValidIDs truth table moved: {validBoth} {validAgent} {validSession}");
            return 1;
        }
        var replyProbe = new MoneyBalanceReplyPacket();
        var economyProbe = new EconomyDataPacket();
        var alertProbe = new AlertMessagePacket();

        // Q615: the pay price packet identities. `RequestPayPrice` carries
        // no agent ids and validates none, so the UDP gate's id check does
        // not touch it; `PayPriceReply`'s class defaults the reliable flag
        // on and the template leaves it unencoded, which is the pair the
        // Rust circuit's writer gives a plain-coded payload.
        var payRequestProbe = new RequestPayPricePacket();
        var payReplyProbe = new PayPriceReplyPacket();
        if (payRequestProbe.NeedValidateIDs || payRequestProbe.Header.ID != 161)
        {
            Console.Error.WriteLine("RequestPayPrice moved its ids or validation");
            return 1;
        }
        if (!payReplyProbe.Header.Reliable || payReplyProbe.Header.Zerocoded
            || payReplyProbe.NeedValidateIDs || payReplyProbe.Header.ID != 162)
        {
            Console.Error.WriteLine("PayPriceReply moved its header or validation");
            return 1;
        }

        // The configuration verdicts: one module per section, initialised the
        // way `Initialise` does at startup, with every field the packet can
        // carry read back out. The bad-value variants record the exception the
        // pin throws and the Rust resolver turns into a stopped startup.
        string customSection = """
[Economy]
EconomyModule = BetaGridLikeMoneyModule
SellEnabled = false
PriceEnergyUnit = 1
PriceObjectClaim = 2
PricePublicObjectDecay = 3
PricePublicObjectDelete = 4
PriceParcelClaim = 5
PriceParcelClaimFactor = 1.5
PriceUpload = 7
PriceRentLight = 8
TeleportMinPrice = 9
TeleportPriceExponent = 2.5
EnergyEfficiency = 0.5
PriceObjectRent = 11.5
PriceObjectScaleFactor = 12
PriceParcelRent = 13
PriceGroupCreate = -2
""";
        var variants = new (string Name, string Section)[]
        {
            ("shipped", shipped),
            ("own-name", "[Economy]\neconomymodule = BetaGridLikeMoneyModule\n"),
            ("none", "[Economy]\nEconomyModule = None\n"),
            ("other-module", "[Economy]\nEconomyModule = DTLNSLMoneyModule\n"),
            ("lower-key-first", "[Economy]\neconomymodule = None\nEconomyModule = BetaGridLikeMoneyModule\n"),
            ("upper-key-miss", "[Economy]\nECONOMYMODULE = None\n"),
            ("empty-name", "[Economy]\nEconomyModule =\n"),
            ("lowercase-key-miss", "[Economy]\npriceupload = 7\n"),
            ("custom", customSection),
            ("bad-int", "[Economy]\nPriceUpload = abc\n"),
            ("bad-int-overflow", "[Economy]\nPriceUpload = 2147483648\n"),
            ("bad-float", "[Economy]\nTeleportPriceExponent = abc\n"),
            ("bad-bool", "[Economy]\nSellEnabled = maybe\n"),
        };

        var table = new StringBuilder();
        table.Append("pin ").Append(wantPin).Append('\n');
        table.Append("runtime ").Append(description).Append('\n');
        table.Append("nini ").Append(nini).Append('\n');
        table.Append("openmetaverse ").Append(openmetaverse).Append('\n');
        table.Append("source Source/OpenSim.Region.OptionalModules/World/MoneyModule/SampleMoneyModule.cs\n");
        table.Append("source Source/OpenSim.Region.ClientStack.LindenCaps/BunchOfCaps/BunchOfCaps.cs\n");
        table.Append("source Source/OpenSim.Region.Framework/Scenes/Scene.Inventory.cs\n");
        table.Append("sender SampleMoneyModule.Initialise ReadConfigAndPopulate SendMoneyBalance EconomyDataRequestHandler ApplyUploadCharge\n");
        table.Append("sender LLClientView.SendEconomyData LLClientView.SendMoneyBalance LLClientView.SendAlertMessage\n");
        table.Append("sender SampleMoneyModule.requestPayPrice LocateSceneClientIn\n");
        table.Append("sender LLClientView.HandleRequestPayPrice LLClientView.SendPayPrice\n");
        table.Append("shipped-section RegionServerDefaults.ini [Economy], every key commented\n");

        // The captures: each is a fresh socket, server shell, client and
        // view, so every datagram is the first reliable packet of its circuit
        // at sequence 1.
        byte[] reply = Capture(shipped, 15_000, replyProbe,
            (module, view) => module.SendMoneyBalance(view, agent, session, transaction));
        byte[] alert = Capture(shipped, 15_000, alertProbe,
            (module, view) => module.SendMoneyBalance(view, other, session, transaction));
        byte[] economy = Capture(shipped, 15_000, economyProbe,
            (module, view) => module.EconomyDataRequestHandler(view));
        byte[] economyCustom = Capture(customSection, 777, economyProbe,
            (module, view) => module.EconomyDataRequestHandler(view));
        // A module named elsewhere registers nothing on the wire: AddRegion's
        // guard skips the OnNewClient subscription, so no handler is ever
        // attached. The methods themselves carry no enabled check, and a
        // direct call still sends — the verdict below records that the gate
        // is the wiring, not the method.
        string disabledDirect = CaptureVerdict("[Economy]\nEconomyModule = None\n", 15_000,
            (module, view) =>
            {
                module.SendMoneyBalance(view, agent, session, transaction);
                module.EconomyDataRequestHandler(view);
            });

        // Q615: the pay price answers. The default price — the field
        // initial's five −2s (SceneObjectPart.cs 237) — answers, because
        // SendPayPrice's guard (2341–2346) skips only an all-zero price; a
        // priced part answers with its values; a child part answers with its
        // linkset root's values and the child's id echoed. Every capture
        // fires through the view's own handler: HandleRequestPayPrice (the
        // table entry at 8649) casts the packet and fires OnRequestPayPrice,
        // which an enabled module's OnNewClient subscribed at 302.
        UUID defaultPart = new("00000000-0000-0000-0000-000061500001");
        UUID customPart = new("00000000-0000-0000-0000-000061500002");
        UUID linkRoot = new("00000000-0000-0000-0000-000061500003");
        UUID linkChild = new("00000000-0000-0000-0000-000061500004");
        int[] defaultPay = { -2, -2, -2, -2, -2 };
        int[] customPay = { 100, 200, 300, 400, 500 };
        int[] rootPay = { 10, 20, 30, 40, 50 };
        int[] childPay = { 90, 91, 92, 93, 94 };
        int[] zeroPay = { 0, 0, 0, 0, 0 };

        byte[] payPrice = CapturePayPrice(shipped,
            SingleGroup(defaultPart, 3, defaultPay), defaultPart, defaultPay);
        byte[] payPriceCustom = CapturePayPrice(shipped,
            SingleGroup(customPart, 4, customPay), customPart, customPay);
        byte[] payPriceChild = CapturePayPrice(shipped,
            LinkGroup(linkRoot, 1, rootPay, linkChild, 2, childPay), linkChild, rootPay);

        // The silence verdicts: the paths that send nothing. The all-zero
        // price the guard skips, the missing part, the missing scene (no
        // presence), the child and deleted presences, the deleted group the
        // full-id lookup filters, and the disabled module whose arrival
        // subscribed nothing — its m_scenes stays empty, so even the module
        // call finds no scene.
        string payAllZero = PayPriceSilence(shipped,
            SingleGroup(defaultPart, 3, zeroPay), defaultPart);
        string payMissingUuid = PayPriceSilence(shipped,
            SingleGroup(customPart, 4, customPay), new("88888888-8888-8888-8888-888888888888"));
        var noPresence = SingleGroup(customPart, 4, customPay);
        noPresence.Presence = false;
        string payMissingScene = PayPriceSilence(shipped, noPresence, customPart);
        var childPresence = SingleGroup(customPart, 4, customPay);
        childPresence.ChildPresence = true;
        string payChildAgent = PayPriceSilence(shipped, childPresence, customPart);
        var deletedPresence = SingleGroup(customPart, 4, customPay);
        deletedPresence.DeletedPresence = true;
        string payDeletedPresence = PayPriceSilence(shipped, deletedPresence, customPart);
        var deletedGroup = SingleGroup(customPart, 4, customPay);
        deletedGroup.DeletedGroup = true;
        string payDeletedGroup = PayPriceSilence(shipped, deletedGroup, customPart);
        var unregistered = SingleGroup(customPart, 4, customPay);
        unregistered.Registered = false;
        string payDisabledModule = PayPriceSilence("[Economy]\nEconomyModule = None\n",
            unregistered, customPart);

        // The decoded captures carry the module's own values: the shipped
        // section advertises the row's three numbers and the parcel region's
        // capacity, the custom section its own, and the reply carries the
        // ids the call passed with an empty balance and a zeroed transaction
        // info. The oracle fails here rather than recording a capture whose
        // fields moved.
        var replyPacket = (MoneyBalanceReplyPacket)Decode(reply);
        RequireHeader(replyPacket, replyProbe);
        RequireID(replyPacket.MoneyData.AgentID, agent, "the reply's agent");
        RequireID(replyPacket.MoneyData.TransactionID, transaction, "the reply's transaction");
        if (!replyPacket.MoneyData.TransactionSuccess || replyPacket.MoneyData.MoneyBalance != 0
            || replyPacket.MoneyData.SquareMetersCredit != 0 || replyPacket.MoneyData.SquareMetersCommitted != 0
            || replyPacket.MoneyData.Description.Length != 0)
            throw new InvalidOperationException("the reply's money data moved");
        if (replyPacket.TransactionInfo.TransactionType != 0 || replyPacket.TransactionInfo.Amount != 0
            || replyPacket.TransactionInfo.IsSourceGroup || replyPacket.TransactionInfo.IsDestGroup
            || replyPacket.TransactionInfo.ItemDescription.Length != 0
            || !replyPacket.TransactionInfo.SourceID.Equals(UUID.Zero)
            || !replyPacket.TransactionInfo.DestID.Equals(UUID.Zero))
            throw new InvalidOperationException("the reply's transaction info moved");
        var alertPacket = (AlertMessagePacket)Decode(alert);
        RequireHeader(alertPacket, alertProbe);
        byte[] alertMessage = Util.StringToBytes256("Unable to send your money balance to you!");
        if (!alertPacket.AlertData.Message.AsSpan().SequenceEqual(alertMessage))
            throw new InvalidOperationException("the alert text moved");
        var economyPacket = (EconomyDataPacket)Decode(economy);
        RequireHeader(economyPacket, economyProbe);
        RequireEconomy(economyPacket, 15_000, custom: false);
        var economyCustomPacket = (EconomyDataPacket)Decode(economyCustom);
        RequireHeader(economyCustomPacket, economyProbe);
        RequireEconomy(economyCustomPacket, 777, custom: true);
        var payPricePacket = (PayPriceReplyPacket)Decode(payPrice);
        RequireHeader(payPricePacket, payReplyProbe);
        RequirePayPrice(payPricePacket, defaultPart, defaultPay);
        var payPriceCustomPacket = (PayPriceReplyPacket)Decode(payPriceCustom);
        RequireHeader(payPriceCustomPacket, payReplyProbe);
        RequirePayPrice(payPriceCustomPacket, customPart, customPay);
        var payPriceChildPacket = (PayPriceReplyPacket)Decode(payPriceChild);
        RequireHeader(payPriceChildPacket, payReplyProbe);
        RequirePayPrice(payPriceChildPacket, linkChild, rootPay);

        foreach (var (name, section) in variants)
        {
            table.Append("=== variant ").Append(name).Append('\n');
            table.Append("section ").Append(Escape(section)).Append('\n');
            var module = new SampleMoneyModule();
            try
            {
                module.Initialise(LoadIni(section));
            }
            catch (Exception error)
            {
                table.Append("initialise threw ").Append(error.GetType().Name).Append(' ')
                    .Append(Escape(error.Message.Split('\n')[0])).Append('\n');
                continue;
            }
            table.Append("enabled ").Append(Bool((bool)Field(module, "m_enabled"))).Append('\n');
            table.Append("sell_enabled ").Append(Bool((bool)Field(module, "m_sellEnabled"))).Append('\n');
            // The keys are the Rust MoneyModuleConfig's field names, so the
            // Rust resolver's tests can compare a variant's row field for
            // field.
            foreach ((string field, string key) in new[]
            {
                ("PriceEnergyUnit", "price_energy_unit"),
                ("PriceGroupCreate", "price_group_create"),
                ("PriceObjectClaim", "price_object_claim"),
                ("PriceObjectRent", "price_object_rent"),
                ("PriceObjectScaleFactor", "price_object_scale_factor"),
                ("PriceParcelClaim", "price_parcel_claim"),
                ("PriceParcelClaimFactor", "price_parcel_claim_factor"),
                ("PriceParcelRent", "price_parcel_rent"),
                ("PricePublicObjectDecay", "price_public_object_decay"),
                ("PricePublicObjectDelete", "price_public_object_delete"),
                ("PriceRentLight", "price_rent_light"),
                ("PriceUpload", "price_upload"),
                ("TeleportMinPrice", "teleport_min_price"),
                ("TeleportPriceExponent", "teleport_price_exponent"),
                ("ObjectCount", "object_count"),
                ("EnergyEfficiency", "energy_efficiency"),
            })
            {
                object value = Field(module, field);
                table.Append(key).Append(' ')
                    .Append(value is float f ? f.ToString("R", CultureInfo.InvariantCulture) : value.ToString()).Append('\n');
            }
            table.Append("name ").Append(module.Name).Append('\n');
            table.Append("upload_charge ").Append(module.UploadCharge).Append('\n');
            table.Append("group_creation_charge ").Append(module.GroupCreationCharge).Append('\n');
            table.Append("get_balance ").Append(module.GetBalance(agent)).Append('\n');
            table.Append("upload_covered ").Append(Bool(module.UploadCovered(agent, 100))).Append('\n');
            // Q708: the charge the upload cap applies runs through this
            // method. The shipped module's is empty, so the call returns
            // and leaves the balance where it was; a throw would stop the
            // oracle here.
            int balanceBefore = module.GetBalance(agent);
            module.ApplyUploadCharge(agent, 100, "Asset upload");
            int balanceAfter = module.GetBalance(agent);
            table.Append("apply_upload_charge silent ")
                .Append(Bool(balanceBefore == balanceAfter)).Append('\n');
            table.Append("amount_covered ").Append(Bool(module.AmountCovered(agent, 100))).Append('\n');
            MethodInfo transfer = typeof(SampleMoneyModule).GetMethod(
                "doMoneyTransfer", BindingFlags.Instance | BindingFlags.NonPublic);
            object moved = transfer.Invoke(module, new object[] { agent, other, 5, 2, "desc" });
            table.Append("do_money_transfer ").Append(Bool((bool)moved)).Append('\n');
        }

        table.Append("=== packets\n");
        table.Append("money_balance_request need_validate_ids true\n");
        table.Append("money_balance_request validids_both true\n");
        table.Append("money_balance_request validids_agent_differs false\n");
        table.Append("money_balance_request validids_session_differs false\n");
        foreach (var (label, probe) in new (string, Packet)[]
        {
            ("money_balance_reply", replyProbe),
            ("economy_data", economyProbe),
            ("alert_message", alertProbe),
        })
        {
            table.Append(label).Append(" id ").Append(probe.Header.ID).Append('\n');
            table.Append(label).Append(" reliable ").Append(Bool(probe.Header.Reliable)).Append('\n');
            table.Append(label).Append(" zerocoded ").Append(Bool(probe.Header.Zerocoded)).Append('\n');
            table.Append(label).Append(" need_validate_ids ").Append(Bool(probe.NeedValidateIDs)).Append('\n');
        }
        table.Append("disabled_module direct_match_and_economy ").Append(disabledDirect).Append('\n');

        table.Append("=== pay_price\n");
        table.Append("request_pay_price id ").Append(payRequestProbe.Header.ID).Append('\n');
        table.Append("request_pay_price need_validate_ids ").Append(Bool(payRequestProbe.NeedValidateIDs)).Append('\n');
        table.Append("pay_price_reply id ").Append(payReplyProbe.Header.ID).Append('\n');
        table.Append("pay_price_reply reliable ").Append(Bool(payReplyProbe.Header.Reliable)).Append('\n');
        table.Append("pay_price_reply zerocoded ").Append(Bool(payReplyProbe.Header.Zerocoded)).Append('\n');
        table.Append("pay_price_reply need_validate_ids ").Append(Bool(payReplyProbe.NeedValidateIDs)).Append('\n');
        table.Append("payprice_default captured 1 datagram ").Append(payPrice.Length).Append('\n');
        table.Append("payprice_custom captured 1 datagram ").Append(payPriceCustom.Length).Append('\n');
        table.Append("payprice_child captured 1 datagram ").Append(payPriceChild.Length).Append('\n');
        table.Append("payprice_all_zero ").Append(payAllZero).Append('\n');
        table.Append("payprice_missing_uuid ").Append(payMissingUuid).Append('\n');
        table.Append("payprice_missing_scene ").Append(payMissingScene).Append('\n');
        table.Append("payprice_child_agent ").Append(payChildAgent).Append('\n');
        table.Append("payprice_deleted_presence ").Append(payDeletedPresence).Append('\n');
        table.Append("payprice_deleted_group ").Append(payDeletedGroup).Append('\n');
        table.Append("disabled_module request_pay_price ").Append(payDisabledModule).Append('\n');

        string output = args[0];
        Directory.CreateDirectory(output);
        File.WriteAllText(Path.Combine(output, "config.txt"), table.ToString());

        WriteCapture(output, "reply", reply, wantPin, description, nini, openmetaverse,
            "sender SampleMoneyModule.SendMoneyBalance LLClientView.SendMoneyBalance LLUDPServer.SendPacketData",
            $"agent {agent} session {session} transaction {transaction} match true",
            replyProbe);
        WriteCapture(output, "alert", alert, wantPin, description, nini, openmetaverse,
            "sender SampleMoneyModule.SendMoneyBalance LLClientView.SendAlertMessage LLUDPServer.SendPacketData",
            $"agent {agent} session {session} transaction {transaction} match false alert Unable to send your money balance to you!",
            alertProbe);
        WriteCapture(output, "economy", economy, wantPin, description, nini, openmetaverse,
            "sender SampleMoneyModule.EconomyDataRequestHandler LLClientView.SendEconomyData LLUDPServer.SendPacketData",
            $"agent {agent} session {session} object_capacity 15000 section shipped",
            economyProbe);
        WriteCapture(output, "economy-custom", economyCustom, wantPin, description, nini, openmetaverse,
            "sender SampleMoneyModule.EconomyDataRequestHandler LLClientView.SendEconomyData LLUDPServer.SendPacketData",
            $"agent {agent} session {session} object_capacity 777 section custom",
            economyProbe);
        WriteCapture(output, "payprice", payPrice, wantPin, description, nini, openmetaverse,
            "sender LLClientView.HandleRequestPayPrice SampleMoneyModule.requestPayPrice LLClientView.SendPayPrice LLUDPServer.SendPacketData",
            $"agent {agent} session {session} object {defaultPart} group_root {defaultPart} pay_price {string.Join(" ", defaultPay)}",
            payReplyProbe);
        WriteCapture(output, "payprice-custom", payPriceCustom, wantPin, description, nini, openmetaverse,
            "sender LLClientView.HandleRequestPayPrice SampleMoneyModule.requestPayPrice LLClientView.SendPayPrice LLUDPServer.SendPacketData",
            $"agent {agent} session {session} object {customPart} group_root {customPart} pay_price {string.Join(" ", customPay)}",
            payReplyProbe);
        WriteCapture(output, "payprice-child", payPriceChild, wantPin, description, nini, openmetaverse,
            "sender LLClientView.HandleRequestPayPrice SampleMoneyModule.requestPayPrice LLClientView.SendPayPrice LLUDPServer.SendPacketData",
            $"agent {agent} session {session} object {linkChild} group_root {linkRoot} pay_price {string.Join(" ", rootPay)} child_pay_price {string.Join(" ", childPay)}",
            payReplyProbe);

        Console.WriteLine("reply " + reply.Length + " alert " + alert.Length
            + " economy " + economy.Length + " economy-custom " + economyCustom.Length
            + " payprice " + payPrice.Length + " payprice-custom " + payPriceCustom.Length
            + " payprice-child " + payPriceChild.Length);
        Console.WriteLine("ORACLE:0");
        return 0;

        /// <summary>
        /// One capture: a fresh listener, LLUDPServer shell, LLUDPClient at
        /// sequence 1, LLClientView shell over a Scene shell, and the pinned
        /// module over one config section. The action drives the module; the
        /// Task outbox is flushed the way the server's send loop does; the
        /// datagram is checked against the probe packet's own identity.
        /// </summary>
        byte[] Capture(string section, int capacity, Packet probe,
            Action<SampleMoneyModule, LLClientView> act)
        {
            using var harness = new MoneyHarness(agent, session, capacity);
            act(harness.Module(LoadIni(section)), harness.View);
            harness.Flush();
            byte[] got = harness.ReceiveOne();
            CheckWire(got, probe);
            return got;
        }

        /// <summary>The disabled module's direct-call verdict, for config.txt.</summary>
        string CaptureVerdict(string section, int capacity, Action<SampleMoneyModule, LLClientView> act)
        {
            using var harness = new MoneyHarness(agent, session, capacity);
            act(harness.Module(LoadIni(section)), harness.View);
            harness.Flush();
            // Both calls queue into the same Task outbox: the reply first,
            // the economy data behind it. Collect until the socket falls
            // quiet.
            var sizes = new List<int>();
            while (sizes.Count < 8)
            {
                byte[] got = harness.TryReceiveOne(250);
                if (got == null)
                    break;
                sizes.Add(got.Length);
            }
            return sizes.Count == 0
                ? "silent"
                : "captured " + sizes.Count + " datagrams " + string.Join(" ", sizes);
        }

        /// <summary>
        /// One pay price capture (Q615): a fresh harness with the seeded
        /// scene, the module over one config section, and the request fired
        /// through the view's own handler — HandleRequestPayPrice casts the
        /// packet and fires OnRequestPayPrice with ObjectData.ObjectID, the
        /// subscription an enabled module's OnNewClient made at 302. The
        /// datagram is checked against the probe packet's identity and the
        /// reply's fields before it is returned.
        /// </summary>
        byte[] CapturePayPrice(string section, PayPriceSeed seed, UUID request, int[] payPrice)
        {
            using var harness = new MoneyHarness(agent, session, 15_000);
            var module = harness.Module(LoadIni(section));
            harness.SeedPayPrice(seed, module);
            FireRequestPayPrice(harness.View, request);
            harness.Flush();
            byte[] got = harness.ReceiveOne();
            CheckWire(got, payReplyProbe);
            RequirePayPrice((PayPriceReplyPacket)Decode(got), request, payPrice);
            return got;
        }

        /// <summary>
        /// The silence verdict (Q615): the request fired through the same
        /// path and the socket stayed quiet, or what arrived instead.
        /// </summary>
        string PayPriceSilence(string section, PayPriceSeed seed, UUID request)
        {
            using var harness = new MoneyHarness(agent, session, 15_000);
            var module = harness.Module(LoadIni(section));
            harness.SeedPayPrice(seed, module);
            FireRequestPayPrice(harness.View, request);
            harness.Flush();
            var sizes = new List<int>();
            while (sizes.Count < 8)
            {
                byte[] got = harness.TryReceiveOne(250);
                if (got == null)
                    break;
                sizes.Add(got.Length);
            }
            return sizes.Count == 0
                ? "silent"
                : "sent " + sizes.Count + " datagrams " + string.Join(" ", sizes);
        }

        void WriteCapture(string output, string name, byte[] packet, string pin, string runtime,
            string niniVersion, string openmetaverseVersion, string sender, string parameters, Packet probe)
        {
            var text = new StringBuilder();
            text.Append("pin ").Append(pin).Append('\n');
            text.Append("runtime ").Append(runtime).Append('\n');
            text.Append("nini ").Append(niniVersion).Append('\n');
            text.Append("openmetaverse ").Append(openmetaverseVersion).Append('\n');
            text.Append(sender).Append('\n');
            text.Append(parameters).Append('\n');
            text.Append("header reliable ").Append(Bool(probe.Header.Reliable))
                .Append(" zerocoded ").Append(Bool(probe.Header.Zerocoded))
                .Append(" sequence 1 id ").Append(probe.Header.ID).Append('\n');
            string fieldText = text.ToString();
            using var hasher = IncrementalHash.CreateHash(HashAlgorithmName.SHA256);
            hasher.AppendData(Encoding.UTF8.GetBytes(fieldText));
            hasher.AppendData(packet);
            string digest = Convert.ToHexString(hasher.GetHashAndReset()).ToLowerInvariant();
            File.WriteAllBytes(Path.Combine(output, name + ".bin"), packet);
            File.WriteAllText(Path.Combine(output, name + ".txt"), fieldText);
            File.WriteAllText(Path.Combine(output, name + ".sha256"), digest + "\n");
        }
    }

    /// <summary>
    /// The datagram through the pin's own receive-side decoder
    /// (`Packet.BuildPacket`, the call `LLUDPServer` makes for every packet
    /// it reads): the type, the id, the flags and the sequence of a fresh
    /// circuit's first packet must be the probe packet's own.
    /// </summary>
    static void CheckWire(byte[] got, Packet probe)
    {
        Packet decoded = Decode(got);
        if (decoded.GetType() != probe.GetType())
            throw new InvalidOperationException(
                $"the datagram decoded to {decoded.GetType().Name}, not {probe.GetType().Name}");
        RequireHeader(decoded, probe);
    }

    static Packet Decode(byte[] got)
    {
        if (got.Length < 10)
            throw new InvalidOperationException("datagram shorter than the header");
        int length = got.Length;
        // The zero decode expands zero-run escapes, so it can outgrow the
        // datagram; twice plus slack covers every run shape.
        byte[] zeroBuffer = new byte[got.Length * 2 + 16];
        Packet packet = Packet.BuildPacket(got, ref length, zeroBuffer);
        if (packet == null)
            throw new InvalidOperationException("the datagram did not decode to a known packet");
        return packet;
    }

    static void RequireHeader(Packet decoded, Packet probe)
    {
        if (decoded.Header.Sequence != 1)
            throw new InvalidOperationException("the capture is not sequence 1");
        if (decoded.Header.ID != probe.Header.ID)
            throw new InvalidOperationException($"id {decoded.Header.ID} is not {probe.Header.ID}");
        if (decoded.Header.Reliable != probe.Header.Reliable)
            throw new InvalidOperationException("the reliable flag moved");
        if (decoded.Header.Zerocoded != probe.Header.Zerocoded)
            throw new InvalidOperationException("the zerocoded flag moved");
        if (decoded.NeedValidateIDs != probe.NeedValidateIDs)
            throw new InvalidOperationException("the id validation moved");
    }

    static void RequireID(UUID actual, UUID expected, string what)
    {
        if (!actual.Equals(expected))
            throw new InvalidOperationException(what + " moved");
    }

    /// <summary>
    /// The economy packet's Info block: the shipped section carries the row's
    /// three numbers with the defaults around them, the custom section every
    /// value it set. ObjectCapacity is the region's and ObjectCount the
    /// module's never-set field, in both.
    /// </summary>
    static void RequireEconomy(EconomyDataPacket packet, int capacity, bool custom)
    {
        if (packet.Info.ObjectCapacity != capacity || packet.Info.ObjectCount != 0)
            throw new InvalidOperationException("the economy packet's region fields moved");
        if (custom)
        {
            if (packet.Info.PriceEnergyUnit != 1 || packet.Info.PriceObjectClaim != 2
                || packet.Info.PricePublicObjectDecay != 3 || packet.Info.PricePublicObjectDelete != 4
                || packet.Info.PriceParcelClaim != 5 || packet.Info.PriceParcelClaimFactor != 1.5f
                || packet.Info.PriceUpload != 7 || packet.Info.PriceRentLight != 8
                || packet.Info.TeleportMinPrice != 9 || packet.Info.TeleportPriceExponent != 2.5f
                || packet.Info.EnergyEfficiency != 0.5f || packet.Info.PriceObjectRent != 11.5f
                || packet.Info.PriceObjectScaleFactor != 12f || packet.Info.PriceParcelRent != 13
                || packet.Info.PriceGroupCreate != -2)
                throw new InvalidOperationException("the custom economy values did not reach the packet");
            return;
        }
        if (packet.Info.PriceEnergyUnit != 0 || packet.Info.PriceObjectClaim != 0
            || packet.Info.PricePublicObjectDecay != 4 || packet.Info.PricePublicObjectDelete != 0
            || packet.Info.PriceParcelClaim != 0 || packet.Info.PriceParcelClaimFactor != 1f
            || packet.Info.PriceUpload != 0 || packet.Info.PriceRentLight != 0
            || packet.Info.TeleportMinPrice != 0 || packet.Info.TeleportPriceExponent != 2f
            || packet.Info.EnergyEfficiency != 1f || packet.Info.PriceObjectRent != 0f
            || packet.Info.PriceObjectScaleFactor != 10f || packet.Info.PriceParcelRent != 0
            || packet.Info.PriceGroupCreate != -1)
            throw new InvalidOperationException("the shipped economy values moved");
    }

    /// <summary>
    /// The request fired the way the handler table does it:
    /// HandleRequestPayPrice (LLClientView.cs 11437–11441, registered at
    /// 8649) casts the packet and fires OnRequestPayPrice with
    /// ObjectData.ObjectID — the part's full id the viewer writes.
    /// </summary>
    static void FireRequestPayPrice(LLClientView view, UUID request)
    {
        var packet = new RequestPayPricePacket();
        packet.ObjectData.ObjectID = request;
        MethodInfo handler = typeof(LLClientView).GetMethod(
            "HandleRequestPayPrice", BindingFlags.Static | BindingFlags.NonPublic);
        if (handler == null)
            throw new InvalidOperationException("HandleRequestPayPrice was not found");
        handler.Invoke(null, new object[] { view, packet });
    }

    /// <summary>
    /// The pay price reply's fields: the requested object's id echoed back,
    /// DefaultPayPrice the first price value, and the four buttons the
    /// remaining four in order (SendPayPrice 2348–2370).
    /// </summary>
    static void RequirePayPrice(PayPriceReplyPacket packet, UUID request, int[] payPrice)
    {
        if (!packet.ObjectData.ObjectID.Equals(request))
            throw new InvalidOperationException("the reply's object moved");
        if (packet.ObjectData.DefaultPayPrice != payPrice[0])
            throw new InvalidOperationException("the reply's default price moved");
        if (packet.ButtonData is null || packet.ButtonData.Length != 4)
            throw new InvalidOperationException("the reply's button count moved");
        for (int index = 0; index < 4; index++)
            if (packet.ButtonData[index].PayButton != payPrice[index + 1])
                throw new InvalidOperationException("the reply's buttons moved");
    }

    /// <summary>A seed holding one solo part, its own root.</summary>
    static PayPriceSeed SingleGroup(UUID id, uint localId, int[] payPrice)
    {
        var seed = new PayPriceSeed();
        var group = new PayPriceGroup();
        group.Root.Id = id;
        group.Root.LocalId = localId;
        group.Root.PayPrice = payPrice;
        seed.Groups.Add(group);
        return seed;
    }

    /// <summary>A seed holding one linkset: a root part and a child with a
    /// price of its own, which the reply must not carry.</summary>
    static PayPriceSeed LinkGroup(
        UUID rootId, uint rootLocalId, int[] rootPay,
        UUID childId, uint childLocalId, int[] childPay)
    {
        var seed = new PayPriceSeed();
        var group = new PayPriceGroup();
        group.Root.Id = rootId;
        group.Root.LocalId = rootLocalId;
        group.Root.PayPrice = rootPay;
        var child = new PayPricePart();
        child.Id = childId;
        child.LocalId = childLocalId;
        child.PayPrice = childPay;
        group.Children.Add(child);
        seed.Groups.Add(group);
        return seed;
    }

    static object Field(object target, string name)
    {
        FieldInfo field = typeof(SampleMoneyModule).GetField(
            name, BindingFlags.Instance | BindingFlags.Public | BindingFlags.NonPublic);
        if (field == null)
            throw new InvalidOperationException(name + " was not found");
        return field.GetValue(target);
    }

    static IConfigSource LoadIni(string text)
    {
        // The pin reads its sections from files; the same reader takes the
        // text through a temp file rather than a stream constructor whose
        // load timing this oracle should not depend on.
        string dir = Path.Combine(Path.GetTempPath(), "ferroan-money-oracle-" + Guid.NewGuid().ToString("N"));
        Directory.CreateDirectory(dir);
        string path = Path.Combine(dir, "economy.ini");
        File.WriteAllText(path, text);
        return new IniConfigSource(path);
    }

    static string IniSection(string text, string name)
    {
        string[] lines = text.Replace("\r\n", "\n").Split('\n');
        var section = new List<string>();
        bool inside = false;
        foreach (string line in lines)
        {
            if (line.StartsWith("[", StringComparison.Ordinal))
            {
                if (inside)
                    break;
                inside = line.Trim() == "[" + name + "]";
            }
            if (inside)
                section.Add(line);
        }
        if (!inside || section.Count == 0)
            throw new InvalidOperationException("no [" + name + "] section");
        return string.Join("\n", section) + "\n";
    }

    static string Escape(string value)
    {
        return value.Replace("\\", "\\\\").Replace("\n", "\\n").Replace("\r", "\\r").Replace("\t", "\\t");
    }

    static string Bool(bool value)
    {
        return value ? "true" : "false";
    }

    /// <summary>The text of one member, from its signature to its closing brace.</summary>
    static string Member(string source, string signature)
    {
        string body = Extract(source, signature);
        if (body == null)
            throw new InvalidOperationException(signature + " was not found");
        return body;
    }

    static void Require(string source, string needle, int window, string within)
    {
        if (window == 0)
        {
            if (!source.Contains(needle, StringComparison.Ordinal))
                throw new InvalidOperationException("the pin no longer contains: " + needle);
            return;
        }
        if (!WindowHas(source, needle, window, within))
            throw new InvalidOperationException(needle + " no longer carries: " + within);
    }

    static string Extract(string source, string signature)
    {
        int at = source.IndexOf(signature, StringComparison.Ordinal);
        if (at < 0)
            return null;
        int brace = source.IndexOf('{', at);
        if (brace < 0)
            return null;
        int depth = 0;
        for (int i = brace; i < source.Length; i++)
        {
            if (source[i] == '{')
                depth++;
            else if (source[i] == '}')
            {
                depth--;
                if (depth == 0)
                    return source.Substring(at, i - at + 1);
            }
        }
        return null;
    }

    static bool WindowHas(string text, string marker, int window, string needle)
    {
        int at = text.IndexOf(marker, StringComparison.Ordinal);
        if (at < 0)
            return false;
        int end = Math.Min(text.Length, at + window);
        return text.Substring(at, end - at).Contains(needle, StringComparison.Ordinal);
    }

    static void SetMember(object target, string name, object value)
    {
        for (Type cursor = target.GetType(); cursor != null; cursor = cursor.BaseType)
        {
            FieldInfo field = cursor.GetField(name, BindingFlags.Instance | BindingFlags.Public | BindingFlags.NonPublic);
            if (field != null)
            {
                field.SetValue(target, value);
                return;
            }
        }
        throw new InvalidOperationException(name + " was not found");
    }

    static string Git(string cwd, params string[] args)
    {
        var start = new ProcessStartInfo
        {
            FileName = "git",
            WorkingDirectory = cwd,
            RedirectStandardOutput = true,
            RedirectStandardError = true,
            UseShellExecute = false,
        };
        foreach (string arg in args)
            start.ArgumentList.Add(arg);
        using var process = Process.Start(start);
        if (process == null)
            return "";
        string output = process.StandardOutput.ReadToEnd();
        process.WaitForExit();
        if (process.ExitCode != 0)
            return "";
        return output.Trim();
    }

    /// <summary>
    /// One capture's socket, server shell, client at sequence 1 and view
    /// shell: an uninitialized LLUDPServer over a bound socket, a real
    /// LLUDPClient with the stock throttle rates, and an uninitialized
    /// LLClientView carrying the ids and a Scene shell whose RegionInfo
    /// reports one object capacity. The packet classes, the serializers and
    /// the send path are the pin's own.
    /// </summary>
    sealed class MoneyHarness : IDisposable
    {
        public UdpClient Listener { get; }
        public LLUDPClient Client { get; }
        public LLClientView View { get; }
        public UUID AgentId { get; }
        public Scene ShellScene { get; }

        public MoneyHarness(UUID agent, UUID session, int capacity)
        {
            AgentId = agent;
            Listener = new UdpClient(new IPEndPoint(IPAddress.Loopback, 0));
            IPEndPoint remote = (IPEndPoint)Listener.Client.LocalEndPoint;
            Socket serverSocket = new(AddressFamily.InterNetwork, SocketType.Dgram, ProtocolType.Udp);
            serverSocket.Bind(new IPEndPoint(IPAddress.Loopback, 0));
            LLUDPServer server = (LLUDPServer)RuntimeHelpers.GetUninitializedObject(typeof(LLUDPServer));
            SetMember(server, "m_udpSocket", serverSocket);
            ThrottleRates rates = new(new IniConfigSource(new StringReader("")));
            TokenBucket parent = new(null, rates.Total, rates.Total);
            Client = new LLUDPClient(server, rates, parent, 1, UUID.Zero, remote, 0, 0);
            if (!Client.IsConnected)
                throw new InvalidOperationException("client is not connected");
            // A fresh bucket starts empty and skips its first drip for 1000
            // clock seconds (`TokenBucket.cs` 184), so `RemoveTokens` finds
            // no tokens and the Task outbox would hold the capture forever.
            // Rewinding `m_lastDrip` over the whole chain lets the first drip
            // fill every bucket to its burst; the capture needs the send path
            // only, and each bucket's burst (Task 185 bytes) covers a packet.
            Prime(parent);
            TokenBucket adaptive = (TokenBucket)Get(Client, "m_throttleClient");
            Prime(adaptive);
            foreach (TokenBucket bucket in (Array)Get(Client, "m_throttleCategories"))
                Prime(bucket);
            // LLClientView's real constructor subscribes HandleHasUpdates and
            // HandleQueueEmpty (543–544); this shell skips it, and an empty
            // queue would otherwise fire the null event. The no-ops report no
            // refill: the capture needs the send path only.
            Client.HasUpdates += _ => false;
            Client.OnQueueEmpty += _ => { };
            View = (LLClientView)RuntimeHelpers.GetUninitializedObject(typeof(LLClientView));
            SetMember(View, "m_udpServer", server);
            SetMember(View, "m_udpClient", Client);
            SetMember(View, "m_agentId", agent);
            SetMember(View, "m_sessionId", session);
            RegionInfo info = (RegionInfo)RuntimeHelpers.GetUninitializedObject(typeof(RegionInfo));
            SetMember(info, "m_objectCapacity", capacity);
            Scene scene = (Scene)RuntimeHelpers.GetUninitializedObject(typeof(Scene));
            SetMember(scene, "<RegionInfo>k__BackingField", info);
            SetMember(View, "m_scene", scene);
            ShellScene = scene;
        }

        /// <summary>
        /// Seeds the scene shell the way the pay price path reads it (Q615):
        /// a SceneGraph carrying the two lookup locks, the presence map and
        /// the parts-by-full-id map, and — for a registered module — the
        /// m_scenes entry AddRegion's enabled branch makes (137–160) plus
        /// the 302 subscription on the view's event. The presence and part
        /// shells are uninitialized objects with the flags and fields the
        /// lookups read set; the real constructors' side effects are outside
        /// this path. The lookups, the guard and the send path are the pin's
        /// own.
        /// </summary>
        public void SeedPayPrice(PayPriceSeed seed, SampleMoneyModule module)
        {
            var graph = (SceneGraph)RuntimeHelpers.GetUninitializedObject(typeof(SceneGraph));
            SetMember(graph, "m_scenePresencesLock", new ReaderWriterLockSlim());
            SetMember(graph, "m_scenePartsLock", new ReaderWriterLockSlim());
            var presences = new Dictionary<UUID, ScenePresence>();
            if (seed.Presence)
            {
                var presence =
                    (ScenePresence)RuntimeHelpers.GetUninitializedObject(typeof(ScenePresence));
                if (seed.ChildPresence)
                    SetMember(presence, "<IsChildAgent>k__BackingField", true);
                if (seed.DeletedPresence)
                    SetMember(presence, "<IsDeleted>k__BackingField", true);
                presences[AgentId] = presence;
            }
            SetMember(graph, "m_scenePresenceMap", presences);
            var parts = new Dictionary<UUID, SceneObjectPart>();
            foreach (PayPriceGroup group in seed.Groups)
            {
                var groupShell =
                    (SceneObjectGroup)RuntimeHelpers.GetUninitializedObject(typeof(SceneObjectGroup));
                if (seed.DeletedGroup)
                    SetMember(groupShell, "<IsDeleted>k__BackingField", true);
                var root = ShellPart(group.Root, groupShell);
                SetMember(groupShell, "m_rootPart", root);
                parts[group.Root.Id] = root;
                foreach (PayPricePart child in group.Children)
                    parts[child.Id] = ShellPart(child, groupShell);
            }
            SetMember(graph, "m_scenePartsByID", parts);
            SetMember(ShellScene, "m_sceneGraph", graph);
            if (seed.Registered)
            {
                // AddRegion's enabled branch keys the scene by its
                // RegionInfo's handle (153–160); the shell's world locations
                // are zero, so the handle is zero, and LocateSceneClientIn
                // never reads the key back. The disabled guard leaves the
                // dictionary empty, so even a direct call finds no scene.
                var scenes = (Dictionary<ulong, Scene>)Get(module, "m_scenes");
                scenes[0] = ShellScene;
                // What OnNewClient does at 302 for a connected client: the
                // module's requestPayPrice joins the view's event. A
                // disabled module's AddRegion never subscribed OnNewClient,
                // so nothing joins it and firing the event sends nothing.
                MethodInfo handler = typeof(SampleMoneyModule).GetMethod(
                    "requestPayPrice", BindingFlags.Instance | BindingFlags.Public);
                if (handler == null)
                    throw new InvalidOperationException("requestPayPrice was not found");
                View.OnRequestPayPrice += (RequestPayPrice)Delegate.CreateDelegate(
                    typeof(RequestPayPrice), module, handler);
            }
        }

        static SceneObjectPart ShellPart(PayPricePart spec, SceneObjectGroup group)
        {
            var part = (SceneObjectPart)RuntimeHelpers.GetUninitializedObject(typeof(SceneObjectPart));
            // The field initial (SceneObjectPart.cs 237) does not run on an
            // uninitialized object, so the price is always set.
            SetMember(part, "PayPrice", (int[])spec.PayPrice.Clone());
            SetMember(part, "m_parentGroup", group);
            return part;
        }

        public SampleMoneyModule Module(IConfigSource config)
        {
            var module = new SampleMoneyModule();
            module.Initialise(config);
            return module;
        }

        /// <summary>Rewinds a bucket's first-drip skip so the next drip fills it.</summary>
        static void Prime(TokenBucket bucket)
        {
            SetMember(bucket, "m_lastDrip", Util.GetTimeStamp() - 1.0);
        }

        static object Get(object target, string name)
        {
            FieldInfo field = target.GetType().GetField(
                name, BindingFlags.Instance | BindingFlags.Public | BindingFlags.NonPublic);
            if (field == null)
                throw new InvalidOperationException(name + " was not found");
            return field.GetValue(target);
        }

        /// <summary>
        /// Drains the client's outboxes the way `LLUDPServer`'s send loop
        /// does: `DequeueOutgoing` sends what the throttle buckets hold
        /// tokens for, until the queues run dry.
        /// </summary>
        public void Flush()
        {
            for (int i = 0; i < 64 && Client.DequeueOutgoing(); i++)
            {
            }
        }

        public byte[] ReceiveOne()
        {
            Listener.Client.ReceiveTimeout = 2000;
            IPEndPoint from = new(IPAddress.Any, 0);
            return Listener.Receive(ref from);
        }

        /// <summary>One datagram, or null when the socket stays quiet.</summary>
        public byte[] TryReceiveOne(int milliseconds)
        {
            Listener.Client.ReceiveTimeout = milliseconds;
            IPEndPoint from = new(IPAddress.Any, 0);
            try
            {
                return Listener.Receive(ref from);
            }
            catch (SocketException)
            {
                return null;
            }
        }

        public void Dispose()
        {
            Listener.Dispose();
        }
    }

    /// <summary>
    /// One pay price capture's scene contents (Q615): whether the agent has
    /// a presence and what state it is in, whether the module is registered
    /// (AddRegion's enabled branch populates m_scenes and OnNewClient
    /// subscribes the handler; the disabled guard does neither), and the
    /// part shells by their full ids — the map GetSceneObjectPart(UUID)
    /// reads (SceneGraph.cs 1316–1334).
    /// </summary>
    sealed class PayPriceSeed
    {
        public bool Presence = true;
        public bool ChildPresence = false;
        public bool DeletedPresence = false;
        public bool Registered = true;
        public bool DeletedGroup = false;
        public readonly List<PayPriceGroup> Groups = new();
    }

    /// <summary>One linkset: the root part and its children.</summary>
    sealed class PayPriceGroup
    {
        public PayPricePart Root = new();
        public readonly List<PayPricePart> Children = new();
    }

    /// <summary>One part shell: a local id, the full id the viewer writes
    /// into the request, and the five-value price.</summary>
    sealed class PayPricePart
    {
        public uint LocalId;
        public UUID Id;
        public int[] PayPrice = { -2, -2, -2, -2, -2 };
    }
}