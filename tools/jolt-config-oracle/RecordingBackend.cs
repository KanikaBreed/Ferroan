// Copyright (c) 2026 Ferroan contributors
// SPDX-License-Identifier: MIT

// Records the character descriptor and the calls JoltCharacter makes while the
// file oracle compiles it. Analytic box, sphere and cylinder constructors are
// recorded only when RecordAnalytic is set. SetTerrain's heightfield cook is
// recorded only when RecordTerrain is set. Gravity-factor writes, and the
// vehicle body's friction, damping, sleep, CCD and step-provider calls that
// surround them, are recorded only when RecordGravity is set. CrossingFailure's
// Unpark restore, and LeaveOutOfBounds removing a body, are accepted only when
// RecordCrossing is set. CreateBody then counts a rebuild and returns an
// invalid id instead of cooking. IsBodyAwake
// answers the collision capture. Every other backend method is unexpected:
// this process must not reach JoltPhysicsBackend, and it must not load
// joltc. RecordHeartbeat lets Simulate return without a native step. It
// stays off for the character compile. RayCastLimited is recorded only when
// RecordCamera is set.
using System;
using System.Collections.Generic;
using System.Globalization;
using System.Numerics;
using OpenSim.Region.PhysicsModules.Jolt.Backend;

namespace Ferroan.JoltConfigOracle;

sealed class RecordingBackend : IPhysicsBackend
{
    internal bool CreatedOnce;
    internal CharacterDesc Created;
    // JoltPhysicsBackend.cs 3070 and 3090 copy desc.UserData onto the query
    // marker. Creating that body needs native. This is the assignment.
    internal uint MarkerUserData;
    internal readonly List<Movement> Moves = new();
    internal readonly List<ShapeCall> Shapes = new();
    internal readonly List<float> Masses = new();
    internal readonly List<float> Buoyancies = new();
    internal readonly List<bool> Contacts = new();
    internal readonly List<Vector3> Transforms = new();
    // Simulate's budget, step and capacity reads. Off unless the dilation
    // capture is proving that a successful Simulate returns 1.
    internal bool RecordHeartbeat;
    internal int HeartbeatSteps;
    // Off unless the camera queue is recording RayCastLimited. The scripted
    // hits are the backend's answer. A cast stays unexpected when this is clear.
    internal bool RecordCamera;
    internal bool SpinFirst;
    internal int CameraCasts;
    internal readonly List<RayHit[]> CameraScripts = new();
    internal readonly List<uint> CameraFilters = new();
    // Off unless the sensor query is recording OverlapSphere and
    // TryGetBodyState (JoltScene.cs 963-994). The scripted hits are the
    // backend's answer: each query consumes the next script and fills the
    // caller's span as CollectUniqueBodies does (unique, at most the span),
    // and the stored states answer the identity loop. SensorLog keeps the
    // query and resolve calls in the order the handler made them, as the
    // replay compares them. A query stays unexpected when this is clear.
    internal bool RecordSensor;
    internal readonly List<SensorHit[]> SensorScripts = new();
    internal int SensorQueries;
    internal readonly Dictionary<uint, uint> SensorStates = new();
    internal readonly List<string> SensorLog = new();

    // Off unless the avatar-status diagnostic is recording the per-avatar
    // terrain cast (JoltScene.cs 826). Each avatar the handler casts for
    // consumes the next script: a hit answers its point, a null entry answers
    // a miss and leaves the handler's terrainZ NaN. AvatarGroundLog keeps the
    // cast and its answer in the order the handler made them, as the replay
    // compares them. A cast stays unexpected when this is clear.
    internal bool RecordAvatarGround;
    internal readonly List<RayHit?> AvatarGroundScripts = new();
    internal readonly List<string> AvatarGroundLog = new();
    internal int AvatarGroundCasts;

    // Off unless the avatar-status diagnostic builds one character per
    // reported avatar: `_avatars` is keyed by the handle CreateCharacter
    // answers (JoltScene.cs 1097-1098), so a backend answering the same handle
    // every time would collapse the avatars into one entry. The character
    // compile leaves this clear and keeps its one-character rule.
    internal bool RecordManyCharacters;
    uint _nextCharacter = 1;

    // Off for the character compile. An analytic case sets this and records the
    // dimensions CookPrimShape passes. A vertex array is still unexpected.
    internal bool RecordAnalytic;
    // Off unless CookMeshShape is recording the shape it hands the backend.
    // Analytic, terrain and character captures leave this clear and stay
    // fail-closed on a vertex array.
    internal bool RecordCook;
    internal int RefuseConvex;
    internal bool RefuseCompound;
    internal readonly List<string> CookLog = new();
    uint _nextCook;
    internal int BoxCalls;
    internal int SphereCalls;
    internal int CylinderCalls;
    internal Vector3 BoxHalf;
    internal float SphereRadius;
    internal float CylinderHalfHeight;
    internal float CylinderRadius;

    // Off for the character compile. A heightfield case sets this, then
    // SetTerrain copies the span it was given and returns without cooking.
    internal bool RecordTerrain;
    internal int HeightFieldCalls;
    internal float[] LastHeights = Array.Empty<float>();
    internal int LastSampleCountX;
    internal int LastSampleCountY;
    internal Vector3 LastScale;
    internal int TerrainSets;
    internal ShapeId LastTerrainShape;
    internal Vector3 LastTerrainPosition;

    // Off for the character compile. A gravity case sets this and records
    // SetBodyGravityFactor. The vehicle path's other body calls are ignored
    // only while this is set, so a character compile still fails closed.
    internal bool RecordGravity;
    // Off unless the crossing capture is restoring a parked body or removing one.
    // Those calls are accepted and not stored as gravity writes.
    internal bool RecordCrossing;
    internal int RebuildRequests;
    internal readonly List<uint> RemovedBodies = new();
    internal int Activates;
    internal readonly List<GravityWrite> GravityWrites = new();

    internal readonly record struct GravityWrite(uint Body, float Factor);
    internal readonly record struct Movement(Vector3 Velocity, bool Jump, bool Flying);
    internal readonly record struct ShapeCall(float HalfHeight, float Radius);
    internal readonly record struct SensorHit(uint Handle, uint? UserData);

    public string Name => "recording";
    public string Version => "0";
    public void Dispose() { }

    public CharacterId CreateCharacter(in CharacterDesc desc)
    {
        if (CreatedOnce && !RecordManyCharacters)
            throw new InvalidOperationException("the character compile created a second character");
        CreatedOnce = true;
        Created = desc;
        MarkerUserData = desc.UserData;
        // The avatar-status recording builds one character per reported avatar
        // and keys `_avatars` by the handle this answers (JoltScene.cs
        // 1097-1098), so it asks for a distinct handle each time. Every other
        // capture leaves RecordManyCharacters clear and keeps the one-character
        // rule and the handle 1 it was written against.
        return new CharacterId(RecordManyCharacters ? _nextCharacter++ : 1);
    }

    public void SetCharacterMovement(CharacterId character, Vector3 desiredVelocity, bool jump, bool flying)
    {
        Moves.Add(new Movement(desiredVelocity, jump, flying));
    }

    public void SetCharacterShape(CharacterId character, float capsuleHalfHeight, float capsuleRadius)
    {
        Shapes.Add(new ShapeCall(capsuleHalfHeight, capsuleRadius));
    }

    public void SetCharacterMass(CharacterId character, float mass)
    {
        Masses.Add(mass);
    }

    public void SetCharacterBuoyancy(CharacterId character, float buoyancy)
    {
        Buoyancies.Add(buoyancy);
    }

    public void SetCharacterWantsContactEvents(CharacterId character, bool wants)
    {
        Contacts.Add(wants);
    }

    public void SetCharacterTransform(CharacterId character, Vector3 position, Quaternion orientation)
    {
        Transforms.Add(position);
    }

    public void Initialize(in PhysicsBackendSettings settings)
    {
        Unexpected();
    }
    public ShapeId CreateBoxShape(Vector3 halfExtents)
    {
        if (RecordCook)
            return LogBox(halfExtents);
        if (!RecordAnalytic)
            return Unexpected<ShapeId>();
        BoxCalls++;
        BoxHalf = halfExtents;
        return new ShapeId((uint)BoxCalls);
    }
    public ShapeId CreateSphereShape(float radius)
    {
        if (!RecordAnalytic)
            return Unexpected<ShapeId>();
        SphereCalls++;
        SphereRadius = radius;
        return new ShapeId((uint)SphereCalls);
    }
    public ShapeId CreateCapsuleShape(float halfHeight, float radius)
    {
        return Unexpected<ShapeId>();
    }
    public ShapeId CreateCylinderShape(float halfHeight, float radius)
    {
        if (!RecordAnalytic)
            return Unexpected<ShapeId>();
        CylinderCalls++;
        CylinderHalfHeight = halfHeight;
        CylinderRadius = radius;
        return new ShapeId((uint)CylinderCalls);
    }
    public ShapeId CreateConvexHullShape(ReadOnlySpan<Vector3> points)
    {
        if (!RecordCook)
            return Unexpected<ShapeId>();
        if (RefuseConvex > 0)
        {
            RefuseConvex--;
            CookLog.Add("refuse convex");
            throw new InvalidOperationException("scripted convex refusal");
        }
        uint id = ++_nextCook;
        var text = new System.Text.StringBuilder();
        text.Append("call convex ").Append(id.ToString(CultureInfo.InvariantCulture));
        foreach (Vector3 point in points)
            AppendPoint(text, point);
        CookLog.Add(text.ToString());
        return new ShapeId(id);
    }
    public ShapeId CreateMeshShape(ReadOnlySpan<Vector3> vertices, ReadOnlySpan<int> indices)
    {
        if (!RecordCook)
            return Unexpected<ShapeId>();
        uint id = ++_nextCook;
        var text = new System.Text.StringBuilder();
        text.Append("call mesh ").Append(id.ToString(CultureInfo.InvariantCulture));
        foreach (Vector3 point in vertices)
            AppendPoint(text, point);
        text.Append(" indices");
        foreach (int index in indices)
            text.Append(' ').Append(index.ToString(CultureInfo.InvariantCulture));
        CookLog.Add(text.ToString());
        return new ShapeId(id);
    }
    public ShapeId CreateCompoundShape(ReadOnlySpan<CompoundChild> children)
    {
        return Unexpected<ShapeId>();
    }
    public ShapeId CreateHullCompoundShape(ReadOnlySpan<ShapeId> hulls)
    {
        if (!RecordCook)
            return Unexpected<ShapeId>();
        if (RefuseCompound)
        {

            CookLog.Add("refuse compound");
            throw new InvalidOperationException("scripted compound refusal");
        }
        uint id = ++_nextCook;
        var text = new System.Text.StringBuilder();
        text.Append("call compound ").Append(id.ToString(CultureInfo.InvariantCulture));
        foreach (ShapeId hull in hulls)
            text.Append(' ').Append(hull.Value.ToString(CultureInfo.InvariantCulture));
        CookLog.Add(text.ToString());
        return new ShapeId(id);
    }
    public ShapeId CreateHeightFieldShape(ReadOnlySpan<float> heights, int sampleCountX, int sampleCountY, Vector3 scale)
    {
        if (!RecordTerrain)
            return Unexpected<ShapeId>();
        HeightFieldCalls++;
        LastHeights = heights.ToArray();
        LastSampleCountX = sampleCountX;
        LastSampleCountY = sampleCountY;
        LastScale = scale;
        LastTerrainShape = new ShapeId((uint)HeightFieldCalls);
        return LastTerrainShape;
    }
    public ShapeId CreateScaledShape(ShapeId baseShape, Vector3 scale)
    {
        return Unexpected<ShapeId>();
    }
    public bool IsScaleValid(ShapeId shape, Vector3 scale)
    {
        return Unexpected<bool>();
    }
    public void AddShapeRef(ShapeId shape)
    {
        Unexpected();
    }
    public void ReleaseShape(ShapeId shape)
    {
        if (!RecordCook)
            Unexpected();
        CookLog.Add("call release " + shape.Value.ToString(CultureInfo.InvariantCulture));
    }

    ShapeId LogBox(Vector3 halfExtents)
    {
        uint id = ++_nextCook;
        CookLog.Add("call box " + id.ToString(CultureInfo.InvariantCulture) + " "
            + Bits(halfExtents.X) + " " + Bits(halfExtents.Y) + " " + Bits(halfExtents.Z));
        return new ShapeId(id);
    }

    static void AppendPoint(System.Text.StringBuilder text, Vector3 point)
    {
        text.Append(' ').Append(Bits(point.X));
        text.Append(' ').Append(Bits(point.Y));
        text.Append(' ').Append(Bits(point.Z));
    }

    static string Bits(float value)
        => BitConverter.SingleToInt32Bits(value).ToString("X8", CultureInfo.InvariantCulture);
    public BodyId CreateBody(in BodyDesc desc)
    {
        if (RecordCrossing)
        {
            RebuildRequests++;
            return default;
        }
        return Unexpected<BodyId>();
    }
    public void RemoveBody(BodyId body)
    {
        if (RecordCrossing)
        {
            RemovedBodies.Add(body.Value);
            return;
        }
        Unexpected();
    }
    public bool IsBodyValid(BodyId body)
    {
        return Unexpected<bool>();
    }
    public IDisposable AttachStepForceProvider(BodyId body, IStepForceProvider provider)
    {
        if (!RecordGravity)
            return Unexpected<IDisposable>();
        return new GravityAttachment();
    }
    public void SetBodyShape(BodyId body, ShapeId shape, bool recomputeMass)
    {
        Unexpected();
    }
    public void SetBodyMotionType(BodyId body, BodyMotionType motionType, bool activate)
    {
        if (RecordCrossing)
            return;
        Unexpected();
    }
    public void SetBodyLayer(BodyId body, PhysicsLayer layer)
    {
        if (RecordCrossing)
            return;
        Unexpected();
    }
    public void SetBodySensor(BodyId body, bool isSensor)
    {
        if (RecordCrossing)
            return;
        Unexpected();
    }
    public void SetBodyTransform(BodyId body, Vector3 position, Quaternion orientation, bool activate)
    {
        if (RecordCrossing)
            return;
        Unexpected();
    }
    public void MoveKinematicBody(BodyId body, Vector3 position, Quaternion orientation, float seconds)
    {
        Unexpected();
    }
    public void SetBodyPoseAndVelocity(BodyId body, Vector3 position, Quaternion orientation, Vector3 linearVelocity, Vector3 angularVelocity)
    {
        Unexpected();
    }
    public void SetBodyLinearVelocity(BodyId body, Vector3 velocity)
    {
        if (RecordCrossing)
            return;
        Unexpected();
    }
    public void SetBodyAngularVelocity(BodyId body, Vector3 velocity)
    {
        if (RecordCrossing)
            return;
        Unexpected();
    }
    public void SetBodyMass(BodyId body, float mass)
    {
        Unexpected();
    }
    public float GetBodyMass(BodyId body)
    {
        return Unexpected<float>();
    }
    public bool GetBodyEnhancedEdgeRemoval(BodyId body)
    {
        return Unexpected<bool>();
    }
    public bool GetCharacterEnhancedEdgeRemoval(CharacterId character)
    {
        return Unexpected<bool>();
    }
    public Vector3 GetBodyInertiaDiagonal(BodyId body)
    {
        return Unexpected<Vector3>();
    }
    public float GetBodyLinearDamping(BodyId body)
    {
        return Unexpected<float>();
    }
    public void SetBodyDensity(BodyId body, float physicalDensity)
    {
        if (RecordCrossing)
            return;
        Unexpected();
    }
    public void SetBodyFriction(BodyId body, float friction)
    {
        if (!RecordGravity && !RecordCrossing)
            Unexpected();
    }
    public void SetBodyRestitution(BodyId body, float restitution)
    {
        if (!RecordGravity && !RecordCrossing)
            Unexpected();
    }
    public void SetBodyPartMaterial(BodyId body, uint partUserData, float friction, float restitution)
    {
        Unexpected();
    }
    public void SetBodyFrictionMin(BodyId body, bool min)
    {
        if (!RecordGravity)
            Unexpected();
    }
    public float GetShapeVolume(ShapeId shape)
    {
        return Unexpected<float>();
    }
    public Vector3 GetShapeCenterOfMass(ShapeId shape)
    {
        return Unexpected<Vector3>();
    }
    public void SetShapeDensity(ShapeId shape, float density)
    {
        Unexpected();
    }
    public float GetShapeDensity(ShapeId shape)
    {
        return Unexpected<float>();
    }
    public void SetBodyDamping(BodyId body, float linear, float angular)
    {
        if (!RecordGravity && !RecordCrossing)
            Unexpected();
    }
    public void SetBodyGravityFactor(BodyId body, float factor)
    {
        if (!RecordGravity && !RecordCrossing)
            Unexpected();
        if (RecordGravity)
            GravityWrites.Add(new GravityWrite(body.Value, factor));
    }
    public void SetBodyRotationLocks(BodyId body, bool lockX, bool lockY, bool lockZ)
    {
        Unexpected();
    }
    public void ApplyForce(BodyId body, Vector3 force)
    {
        Unexpected();
    }
    public void ApplyTorque(BodyId body, Vector3 torque)
    {
        Unexpected();
    }
    public void ApplyImpulse(BodyId body, Vector3 impulse)
    {
        Unexpected();
    }
    public void ApplyImpulseAtPoint(BodyId body, Vector3 impulse, Vector3 worldPoint)
    {
        Unexpected();
    }
    public void ApplyAngularImpulse(BodyId body, Vector3 angularImpulse)
    {
        Unexpected();
    }
    public void ApplyBuoyancy(BodyId body, float waterHeight, float buoyancy, float linearDrag, float angularDrag)
    {
        Unexpected();
    }
    public void ActivateBody(BodyId body)
    {
        if (!RecordGravity)
            Unexpected();
        Activates++;
    }
    public void DeactivateBody(BodyId body)
    {
        Unexpected();
    }
    public void SetBodyAllowSleeping(BodyId body, bool allow)
    {
        if (!RecordGravity)
            Unexpected();
    }
    public void SetBodyContinuousCollision(BodyId body, ContinuousCollision mode)
    {
        if (!RecordGravity)
            Unexpected();
    }
    public void SetBodyWantsContactEvents(BodyId body, bool wants)
    {
        if (RecordCrossing)
            return;
        Unexpected();
    }
    public bool BodyHadContact(BodyId body)
    {
        return Unexpected<bool>();
    }
    // DispatchContacts reads this for StillTouchingAsleep. A body is awake only
    // when the collision capture put its id here. An id that was not recorded
    // is asleep. Character and note-dilation do not call this method.
    internal readonly Dictionary<uint, bool> AwakeBodies = new();

    public bool IsBodyAwake(BodyId body)
    {
        return AwakeBodies.TryGetValue(body.Value, out bool awake) && awake;
    }
    public bool TryGetBodyUserData(BodyId body, out uint userData)
    {
        userData = default;
        return Unexpected<bool>();
    }
    public bool TryGetBodyState(BodyId body, out BodyState state)
    {
        state = default;
        if (RecordSensor)
        {
            if (SensorStates.TryGetValue(body.Value, out uint userData))
            {
                state.UserData = userData;
                SensorLog.Add("resolve " + body.Value.ToString(CultureInfo.InvariantCulture)
                    + " -> " + userData.ToString("X8", CultureInfo.InvariantCulture));
                return true;
            }
            SensorLog.Add("resolve " + body.Value.ToString(CultureInfo.InvariantCulture) + " -> gone");
            return false;
        }
        if (RecordCrossing)
            return false;
        return Unexpected<bool>();
    }
    public void RemoveCharacter(CharacterId character)
    {
        Unexpected();
    }
    public void ReGroundCharacter(CharacterId character, Vector3 position)
    {
        Unexpected();
    }
    public void AddCharacterImpulse(CharacterId character, Vector3 velocityChange)
    {
        Unexpected();
    }
    public void SetCharacterCarry(CharacterId character, Vector3 velocity)
    {
        Unexpected();
    }
    public void SetCharacterHover(CharacterId character, Func<float, float, float> heightAt, float tau)
    {
        Unexpected();
    }
    public void SetCharacterConstantForce(CharacterId character, Vector3 acceleration)
    {
        Unexpected();
    }
    public bool TryGetCharacterState(CharacterId character, out CharacterState state)
    {
        state = default;
        return Unexpected<bool>();
    }
    public void SetGravity(Vector3 gravity)
    {
        Unexpected();
    }
    public void SetTerrain(ShapeId heightFieldShape, Vector3 position)
    {
        if (!RecordTerrain)
            Unexpected();
        TerrainSets++;
        LastTerrainShape = heightFieldShape;
        LastTerrainPosition = position;
    }
    public void SetWaterHeight(float height)
    {
        Unexpected();
    }
    public bool RayCast(Vector3 origin, Vector3 direction, float maxDistance, QueryFilter filter, out RayHit hit)
    {
        hit = default;
        if (!RecordAvatarGround)
            return Unexpected<bool>();
        // The avatar-status diagnostic casts one ray per avatar it is not NaN
        // about (JoltScene.cs 825-827), so the log counts the casts and the
        // script answers them in order. A cast past the last script is a miss,
        // which is what an unscripted ray answers: the handler leaves its
        // terrainZ NaN rather than throwing, and the recording says so.
        int index = AvatarGroundCasts++;
        AvatarGroundLog.Add("cast " + index.ToString(CultureInfo.InvariantCulture)
            + " filter " + ((uint)filter).ToString(CultureInfo.InvariantCulture)
            + " origin " + SensorHex(origin.X) + " " + SensorHex(origin.Y) + " " + SensorHex(origin.Z)
            + " direction " + SensorHex(direction.X) + " " + SensorHex(direction.Y) + " " + SensorHex(direction.Z)
            + " max " + SensorHex(maxDistance));
        if (index >= AvatarGroundScripts.Count || AvatarGroundScripts[index] is not RayHit answer)
        {
            AvatarGroundLog.Add("answer miss");
            return false;
        }
        hit = answer;
        AvatarGroundLog.Add("answer hit point " + SensorHex(answer.Point.X) + " " + SensorHex(answer.Point.Y)
            + " " + SensorHex(answer.Point.Z) + " body " + answer.Body.Value.ToString(CultureInfo.InvariantCulture)
            + " userdata " + answer.UserData.ToString(CultureInfo.InvariantCulture)
            + " distance " + SensorHex(answer.Distance));
        return true;
    }
    public int RayCastAll(Vector3 origin, Vector3 direction, float maxDistance, QueryFilter filter, Span<RayHit> hits)
    {
        return Unexpected<int>();
    }
    public int RayCastLimited(Vector3 origin, Vector3 direction, float maxDistance, QueryFilter filter, RayCastBudget budget, Span<RayHit> hits, out RayCastStatus status)
    {
        if (!RecordCamera)
        {
            status = default;
            return Unexpected<int>();
        }
        CameraFilters.Add((uint)filter);
        if ((uint)filter != 22u)
            throw new InvalidOperationException("camera filter " + (uint)filter);
        CameraCasts++;
        if (SpinFirst && CameraCasts == 1)
        {
            long start = System.Diagnostics.Stopwatch.GetTimestamp();
            long need = (long)(20.0 * System.Diagnostics.Stopwatch.Frequency / 1000.0);
            while (System.Diagnostics.Stopwatch.GetTimestamp() - start < need) { }
        }
        status = RayCastStatus.Ok;
        if (CameraScripts.Count == 0)
            return 0;
        RayHit[] script = CameraScripts[0];
        CameraScripts.RemoveAt(0);
        int n = Math.Min(script.Length, hits.Length);
        for (int i = 0; i < n; i++)
            hits[i] = script[i];
        return n;
    }
    public int RayCastBody(BodyId body, uint partUserData, Vector3 origin, Vector3 direction, float maxDistance, bool backFaces, RayCastBudget budget, Span<RayHit> hits, out RayCastStatus status)
    {
        status = default;
        return Unexpected<int>();
    }
    public void BeginRayCastBudget()
    {
        if (RecordHeartbeat)
            return;
        Unexpected();
    }
    public long RayCastsRefused(RayCastBudget budget)
    {
        if (RecordHeartbeat)
            return 0;
        return Unexpected<long>();
    }
    static string SensorHex(float value) =>
        BitConverter.ToInt32(BitConverter.GetBytes(value), 0).ToString("X8", CultureInfo.InvariantCulture);

    public int OverlapSphere(Vector3 center, float radius, QueryFilter filter, Span<BodyId> results)
    {
        if (RecordSensor)
        {
            // CollectUniqueBodies (JoltPhysicsBackend.cs 4894-4910): the
            // script stands in for the collide results, the span for the
            // caller's window, unique handles in order, at most the span.
            SensorLog.Add("overlap " + SensorHex(center.X) + " " + SensorHex(center.Y) + " "
                + SensorHex(center.Z) + " " + SensorHex(radius) + " "
                + ((uint)filter).ToString(CultureInfo.InvariantCulture) + " "
                + results.Length.ToString(CultureInfo.InvariantCulture));
            SensorHit[] script = SensorQueries < SensorScripts.Count
                ? SensorScripts[SensorQueries]
                : Array.Empty<SensorHit>();
            SensorQueries++;
            int n = 0;
            foreach (SensorHit hit in script)
            {
                if (n >= results.Length)
                    break;
                if (hit.UserData.HasValue)
                    SensorStates[hit.Handle] = hit.UserData.Value;
                bool dup = false;
                for (int j = 0; j < n; j++)
                    if (results[j].Value == hit.Handle) { dup = true; break; }
                if (!dup)
                    results[n++] = new BodyId(hit.Handle);
            }
            return n;
        }
        return Unexpected<int>();
    }
    public int OverlapBox(Vector3 center, Vector3 halfExtents, Quaternion orientation, QueryFilter filter, Span<BodyId> results)
    {
        return Unexpected<int>();
    }
    public bool ShapeCast(ShapeId shape, Vector3 origin, Quaternion orientation, Vector3 direction, float maxDistance, QueryFilter filter, out RayHit hit)
    {
        hit = default;
        return Unexpected<bool>();
    }
    public bool BodyPenetratesOthers(BodyId body, float tolerance)
    {
        return Unexpected<bool>();
    }
    public PhysicsCapacityStats GetCapacityStats()
    {
        if (RecordHeartbeat || RecordTerrain)
            return default;
        return Unexpected<PhysicsCapacityStats>();
    }
    public StepResult Step(float deltaTime, Span<BodyState> bodyUpdates, Span<CharacterState> characterUpdates, Span<ContactReport> contacts)
    {
        if (RecordHeartbeat)
        {
            HeartbeatSteps++;
            return default;
        }
        return Unexpected<StepResult>();
    }

    sealed class GravityAttachment : IDisposable
    {
        public void Dispose() { }
    }

    static void Unexpected()
        => throw new InvalidOperationException("recording backend: the character compile called a method it does not record");

    static T Unexpected<T>()
        => throw new InvalidOperationException("recording backend: the character compile called a method it does not record");
}
