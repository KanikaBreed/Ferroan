/*
 * Copyright (c) Contributors, http://opensimulator.org/
 * See CONTRIBUTORS.TXT for a full list of copyright holders.
 *
 * Redistribution and use in source and binary forms, with or without
 * modification, are permitted provided that the following conditions are met:
 *     * Redistributions of source code must retain the above copyright
 *       notice, this list of conditions and the following disclaimer.
 *     * Redistributions in binary form must reproduce the above copyright
 *       notice, this list of conditions and the following disclaimer in the
 *       documentation and/or other materials provided with the distribution.
 *     * Neither the name of the OpenSimulator Project nor the
 *       names of its contributors may be used to endorse or promote products
 *       derived from this software without specific prior written permission.
 *
 * THIS SOFTWARE IS PROVIDED BY THE DEVELOPERS ``AS IS'' AND ANY
 * EXPRESS OR IMPLIED WARRANTIES, INCLUDING, BUT NOT LIMITED TO, THE IMPLIED
 * WARRANTIES OF MERCHANTABILITY AND FITNESS FOR A PARTICULAR PURPOSE ARE
 * DISCLAIMED. IN NO EVENT SHALL THE CONTRIBUTORS BE LIABLE FOR ANY
 * DIRECT, INDIRECT, INCIDENTAL, SPECIAL, EXEMPLARY, OR CONSEQUENTIAL DAMAGES
 * (INCLUDING, BUT NOT LIMITED TO, PROCUREMENT OF SUBSTITUTE GOODS OR SERVICES;
 * LOSS OF USE, DATA, OR PROFITS; OR BUSINESS INTERRUPTION) HOWEVER CAUSED AND
 * ON ANY THEORY OF LIABILITY, WHETHER IN CONTRACT, STRICT LIABILITY, OR TORT
 * (INCLUDING NEGLIGENCE OR OTHERWISE) ARISING IN ANY WAY OUT OF THE USE OF THIS
 * SOFTWARE, EVEN IF ADVISED OF THE POSSIBILITY OF SUCH DAMAGE.
 */

// ResolveScriptEngine, AnotherEngineHoldsSavedState and HasHeaderAlias below
// are copied verbatim from
//   Source/OpenSim.Region.Framework/Scenes/Scene.Inventory.cs
//   OpenSim-NGC/OpenSim-Tranquillity @ 7dbaf74dd6d4c520d31875b7e37a31fade29323a
// (the lines the routing port cites: 108-202, 243-252 and 254-265; the file is
// identical at Pin9 41f18f983b). Program.cs checks each verbatim block against
// the pinned file before it generates a fixture, so the expected routes come
// from the pinned code at the pinned revision.
//
// The rig around them is new Ferroan code: a Scene that hands the pinned
// method the controlled engine list RequestModuleInterfaces would return, and
// stubs for the interfaces and item type the method reads. The stubs mirror
// the pinned declarations the resolver touches: IScriptModule's
// ScriptEngineName (IScriptModule.cs), IScriptEngineSelection's HeaderAliases,
// ClaimsScript and AcceptsCompileTarget (IScriptEngineSelection.cs),
// IScriptStateProvider's HasSavedScriptState (IScriptStateProvider.cs) and
// TaskInventoryItem's Flags, ItemID and AssetID (TaskInventoryItem.cs). The
// YEngine stub implements no IScriptEngineSelection, as `Yengine`
// (XMREngine.cs 61) does; the Phlox stub implements both optional interfaces,
// as PhloxEngine (PhloxEngine.cs 65) does, with the "Phlox" header alias
// (PhloxEngineHeader.cs 72) and ClaimsScript false (PhloxEngine.cs 139).
// `UUID` is not a stub: it is the pinned dependency's own
// `OpenMetaverse.UUID` (UtopiaSkye.OpenMetaverse.Types 1.2.9, the version the
// pin's Directory.Build.props references), and the same package's
// `Utils.BytesToString` is the decoder the rez path runs on the script asset
// (SceneObjectPartInventory.cs 553; libopenmetaverse UtilsConversions.cs
// 1894-1902: one trailing NUL stripped, then `Encoding.UTF8.GetString` with
// replacement); Program.cs's raw-byte cases decode through it, so the
// decoding is the pinned runtime's.
// Ferroan changes: Copyright (c) 2026 Ferroan contributors.
// SPDX-License-Identifier: GPL-3.0-or-later AND BSD-3-Clause

using System.Collections.Generic;
using System.Linq;
using OpenMetaverse;
using OpenSim.Framework;
using OpenSim.Region.Framework.Interfaces;

namespace OpenSim.Framework
{
    /// <summary>
    /// Stub of the <c>TaskInventoryItem</c> fields the resolver reads
    /// (TaskInventoryItem.cs 42, 104 and 107).
    /// </summary>
    public class TaskInventoryItem
    {
        public uint Flags { get; set; }
        public UUID ItemID { get; set; }
        public UUID AssetID { get; set; }
    }
}

namespace OpenSim.Region.Framework.Interfaces
{
    /// <summary>
    /// Stub of <c>IScriptModule</c>: the resolver reads only
    /// <c>ScriptEngineName</c> (IScriptModule.cs 55) and type-tests the
    /// engines against the two optional interfaces below.
    /// </summary>
    public interface IScriptModule
    {
        string ScriptEngineName { get; }
    }

    /// <summary>
    /// Stub of <c>IScriptEngineSelection</c> (IScriptEngineSelection.cs
    /// 18-40), with the same members and the same false default for
    /// <c>AcceptsCompileTarget</c>.
    /// </summary>
    public interface IScriptEngineSelection
    {
        IReadOnlyList<string> HeaderAliases { get; }

        bool ClaimsScript(string scriptSource);

        bool AcceptsCompileTarget(ScriptCompileTarget target) => false;
    }

    /// <summary>
    /// Stub of <c>IScriptStateProvider</c> (IScriptStateProvider.cs 6-16).
    /// </summary>
    public interface IScriptStateProvider
    {
        bool HasSavedScriptState(UUID itemID, UUID assetID);

        void DiscardSavedScriptState(UUID itemID) { }
    }
}

namespace OpenSim.Region.Framework.Scenes
{
    /// <summary>
    /// The stub rig the pinned resolver runs on: the controlled engine list
    /// <c>RequestModuleInterfaces</c> returns, in the registration order the
    /// rig gives it (SceneBase.cs 505).
    /// </summary>
    public class Scene
    {
        private readonly IScriptModule[] engines;

        public Scene(params IScriptModule[] engines)
        {
            this.engines = engines;
        }

        public Scene(IEnumerable<IScriptModule> engines)
        {
            this.engines = engines.ToArray();
        }

        /// <summary>The controlled engines, in registration order.</summary>
        public T[] RequestModuleInterfaces<T>()
        {
            return engines.OfType<T>().ToArray();
        }
// ==== PINNED VERBATIM BEGIN: ResolveScriptEngine (Scene.Inventory.cs 108-202) ====
    public IScriptModule ResolveScriptEngine(string defaultEngine, string scriptSource, TaskInventoryItem item = null)
    {
        IScriptModule[] engines = RequestModuleInterfaces<IScriptModule>();

        // A viewer's compile target kept with the item (the editor's "Lua" and "LSL on Lua" choices) comes first,
        // as the editor's choice does in Second Life. Saved state for this item and asset still places a script
        // that already runs elsewhere; an edited script has a new asset and so none.
        if (item is not null)
        {
            ScriptCompileTarget target = ScriptCompileTargets.FromFlags(item.Flags);
            if (target != ScriptCompileTarget.Unspecified)
            {
                foreach (IScriptModule engine in engines)
                {
                    if (engine is IScriptEngineSelection selection && selection.AcceptsCompileTarget(target))
                    {
                        if (!AnotherEngineHoldsSavedState(engines, engine, item))
                            return engine;
                        break;
                    }
                }
            }

            // An engine saved with the script ("engine:<Name>") places it when that engine is loaded here. The choice is
            // changed without changing the script's text (SetScriptEngine), so state another engine saved for the same item
            // and text is from before the choice and does not hold the script there. An engine that is not loaded here
            // leaves the script to the steps below, as a first line naming it does.
            string chosen = ScriptEngineChoices.NameFor(ScriptEngineChoices.FromFlags(item.Flags));
            if (chosen is not null)
            {
                foreach (IScriptModule engine in engines)
                {
                    if (engine.ScriptEngineName == chosen)
                        return engine;
                }
            }
        }

        // the same first-line parse YEngine uses to pick its engine
        if (scriptSource is not null && scriptSource.StartsWith("//"))
        {
            int lineEnd = scriptSource.IndexOf('\n');
            if (lineEnd > 5)
            {
                string firstline = scriptSource[2..lineEnd].Trim();
                int colon = firstline.IndexOf(':');
                if (colon >= 3)
                {
                    string named = firstline[..colon].TrimEnd();
                    foreach (IScriptModule engine in engines)
                    {
                        if (engine.ScriptEngineName == named
                            || (engine is IScriptEngineSelection selection && HasHeaderAlias(selection, named)))
                            return engine;
                    }
                }
            }
        }

        IScriptModule defaultModule = null;
        foreach (IScriptModule engine in engines)
        {
            if (engine.ScriptEngineName == defaultEngine)
            {
                defaultModule = engine;
                break;
            }
        }

        if (item is not null)
        {
            if (defaultModule is IScriptStateProvider defaultState
                && defaultState.HasSavedScriptState(item.ItemID, item.AssetID))
                return defaultModule;

            foreach (IScriptModule engine in engines)
            {
                if (engine != defaultModule && engine is IScriptStateProvider savedState
                    && savedState.HasSavedScriptState(item.ItemID, item.AssetID))
                    return engine;
            }
        }

        // No header and no saved state placed the script. An engine may still ask for it; a script with no source
        // (a crossing that carries its state) has nothing to claim.
        if (!string.IsNullOrEmpty(scriptSource))
        {
            foreach (IScriptModule engine in engines)
            {
                if (engine is IScriptEngineSelection selection && selection.ClaimsScript(scriptSource))
                    return engine;
            }
        }
        return defaultModule;
    }
// ==== PINNED VERBATIM END ====

// ==== PINNED VERBATIM BEGIN: AnotherEngineHoldsSavedState (Scene.Inventory.cs 243-252) ====
    private static bool AnotherEngineHoldsSavedState(IScriptModule[] engines, IScriptModule except, TaskInventoryItem item)
    {
        foreach (IScriptModule engine in engines)
        {
            if (engine != except && engine is IScriptStateProvider state
                && state.HasSavedScriptState(item.ItemID, item.AssetID))
                return true;
        }
        return false;
    }
// ==== PINNED VERBATIM END ====

// ==== PINNED VERBATIM BEGIN: HasHeaderAlias (Scene.Inventory.cs 254-265) ====
    private static bool HasHeaderAlias(IScriptEngineSelection engine, string named)
    {
        IReadOnlyList<string> aliases = engine.HeaderAliases;
        if (aliases is null)
            return false;
        for (int i = 0; i < aliases.Count; i++)
        {
            if (aliases[i] == named)
                return true;
        }
        return false;
    }
// ==== PINNED VERBATIM END ====
    }
}
