package io.mcai.bridge.agent;

import com.google.gson.JsonArray;
import com.google.gson.JsonObject;

import java.io.IOException;
import java.io.Reader;
import java.lang.reflect.Constructor;
import java.lang.reflect.Field;
import java.lang.reflect.Method;
import java.nio.charset.StandardCharsets;
import java.nio.file.Files;
import java.nio.file.Path;
import java.util.Locale;
import java.util.Properties;
import java.util.UUID;

/**
 * Tick hook used by the bridge agent: counts client ticks, samples the real player state, streams
 * it over the loopback IPC connection and applies input commands queued by the control process.
 * All class/member names come from the generated mapping properties; no Minecraft types are referenced.
 */
public final class BridgeHooks {
    private static final Properties MAPPING = new Properties();
    private static String targetClass = "";
    private static String targetMethod = "tick";
    private static String runTickMethod = "runTick";
    private static boolean headless;
    private static long skippedRenderCalls;
    private static volatile boolean renderSkipActive;
    private static int forwardTicks;
    private static int logEvery = 20;
    private static long tickCount;
    private static int errors;
    private static boolean inputOn;
    private static Object originalInput;
    private static long inputStartTick;
    private static int eligibleTicks;
    private static double startX;
    private static double startY;
    private static double startZ;
    private static BridgeServer server;
    private static BlockSampler blockSampler;
    private static EntitySampler entitySampler;
    private static IncrementalTracker tracker;
    private static boolean hooksFailed;
    private static Method blockUpdateGetPos;
    private static Method sectionRunUpdates;
    private static Method chunkLoadGetX;
    private static Method chunkLoadGetZ;
    private static Field forgetPosField;
    private static Field chunkPosX;
    private static Field chunkPosZ;

    private static boolean resolved;
    private static Field playerField;
    private static Field screenField;
    private static Field guiField;
    private static Method guiScreen;
    private static Field inputKeyPresses;
    private static Field inputMoveVector;
    private static java.lang.reflect.Constructor<?> inputStateCtor;
    private static java.lang.reflect.Constructor<?> vec2Ctor;
    private static Method gameModeDropItem;
    private static Method gameModeReleaseUsing;
    private static Method gameModeClick;
    private static Object containerInputPickup;
    private static final java.util.Map<String, Object> CONTAINER_INPUTS = new java.util.HashMap<>();
    private static Method gameModeInteract;
    private static int interactArity = 3;
    private static Constructor<?> entityHitResultCtor;
    private static Method localPlayerStartUsing;
    private static Method startUseItem;
    private static Method gameModeIsDestroying;
    private static Method localPlayerIsHandsBusy;
    private static Method localPlayerIsUsingItem;
    private static Method localPlayerUseRemaining;
    private static Field hitResultField;
    private static Method gameModeEnsureCarried;
    private static Field gameModeCarriedIndexField;
    private static Field experienceLevelField;
    private static Field experienceProgressField;
    private static Field totalExperienceField;
    private static Method itemStackGetDamage;
    private static Method itemStackGetMaxDamage;
    private static Method itemStackGetEnchantments;
    private static Method itemStackGetComponents;
    private static Method itemEnchantmentsEntrySet;
    private static Method enchantmentDescription;
    private static Method dataComponentMapGet;
    private static Method componentGetString;
    private static Object customNameComponentType;
    private static Method livingGetHealth;
    private static Method livingGetMaxHealth;
    private static Method entityGetAirSupply;
    private static Method entityGetMaxAirSupply;
    private static Field playerFoodDataField;
    private static Method foodDataGetFoodLevel;
    private static Method foodDataGetSaturation;
    private static Method livingGetActiveEffects;
    private static Method mobEffectInstanceGetEffect;
    private static Method mobEffectInstanceGetAmplifier;
    private static Method mobEffectInstanceGetDuration;
    private static Method gameModeClickButton;
    private static Object activeClient;
    private static Method levelRegistryAccess;
    private static Method registryAccessRegistryOrThrow;
    private static Method idMapById;
    private static Field localPlayerConnectionField;
    private static Method packetListenerSend;
    private static Constructor<?> renameItemPacketCtor;
    private static Object enchantmentResourceKey;
    private static Class<?> anvilMenuClass;
    private static Method anvilSetItemName;
    private static Class<?> enchantmentMenuClass;
    private static Field enchantCostsField;
    private static Field enchantClueField;
    private static Field enchantLevelClueField;
    private static Method holderValue;
    private static Object mobEffectRegistry;
    private static Field optionsField;
    private static Field optionsKeyUseField;
    private static Method keyMappingSetDown;
    private static Object holdKeyUse;
    private static Object blockRegistry;
    private static String activeBreakRequestId;
    private static String activeBreakAction = "";
    private static String breakBeforeBlockId = "";
    private static int breakBeforeStateId = -1;
    private static String holdUseRequestId = "";
    private static String holdUseActionName = "action_use_hold";
    private static Constructor<?> respawnPacketCtor;
    private static Object respawnAction;
    private static Method packetListenerSendCommand;
    private static Method gameModeGetPlayerMode;
    private static Method livingIsBlocking;
    private static Method localHasPermissions;
    private static Method levelGetWorldBorder;
    private static Method worldBorderIsWithinBounds;
    private static Method packetListenerIsFeatureEnabled;
    private static Method blockRequiredFeatures;
    private static Method itemGetPlayerPovHitResult;
    private static Method levelIsInValidBounds;
    private static Constructor<?> blockPlaceContextCtor;
    private static Method blockPlaceContextCanPlace;
    private static Method blockItemCanPlace;
    private static Method levelEntitiesForRendering;
    private static Method entityGetX;
    private static Method entityGetY;
    private static Method entityGetZ;
    private static Method blockPlaceContextGetClickedPos;
    private static Class<?> blockItemClass;
    private static Method blockItemGetPlacementState;
    private static Method blockItemUpdatePlacementContext;
    private static Method featureElementIsEnabled;
    private static Method levelEnabledFeatures;
    private static Method addEntityGetId;
    private static Method addEntityGetType;
    private static Method addEntityGetX;
    private static Method addEntityGetY;
    private static Method addEntityGetZ;
    private static boolean debugEntityPackets;
    private static Method removeEntitiesGetIds;
    private static Method levelGetEntityForDiag;
    private static final java.util.Map<Integer, Integer> pendingVillagerAdds = new java.util.LinkedHashMap<>();
    private static Constructor<?> beaconPacketCtor;
    private static Object beaconSpeedEffect;
    private static Constructor<?> playerCommandPacketCtor;
    private static Object startFallFlyingAction;
    private static Object clipFluidAny;
    private static Class<?> merchantMenuClass;
    private static Method merchantGetOffers;
    private static Method merchantGetTraderLevel;
    private static Method merchantGetTraderXp;
    private static Method merchantCostA;
    private static Method merchantCostB;
    private static Method merchantResult;
    private static Method merchantUses;
    private static Method merchantMaxUses;
    private static Method merchantOutOfStock;
    private static String pendingTradeRequestId = "";
    private static JsonObject pendingTradeCommand;
    private static int pendingTradeOffer = -1;
    private static int pendingTradeStep;
    private static long pendingTradeStartTick;
    private static JsonObject pendingTradeOfferBefore;
    private static String pendingRespawnRequestId = "";
    private static JsonObject pendingRespawnCommand;
    private static long respawnStartTick;
    private static Class<?> receivingLevelScreenClass;
    private static int respawnPendingLogs;
    private static final java.util.ArrayDeque<JsonObject> SYNTHETIC_COMMANDS = new java.util.ArrayDeque<>();
    private static String outerOperationRequestId = "";
    private static String outerOperationName = "";
    private static JsonObject lastPlayerStateJson = new JsonObject();
    private static Field containerMenuIdField;
    private static int holdUseTicks;
    private static Object holdUseHand;
    private static int holdUseCount;
    private static Field levelField;
    private static Method levelDimension;
    private static Method resourceKeyLocation;
    private static Method getMinBuildHeight;
    private static Method getMaxBuildHeight;
    private static Object lastLevel;
    private static String worldToken = "";
    private static String dimension = "";
    private static int minY;
    private static int maxY;
    private static Field inputField;
    private static Field leftImpulseField;
    private static Field forwardImpulseField;
    private static Field upField;
    private static Field jumpingField;
    private static Field shiftKeyDownField;
    private static Method isCrouching;
    private static Method isSprinting;
    private static Method setSprinting;
    private static Method getEyeHeight;
    private static boolean injectedSprint;
    private static boolean originalSprinting;
    private static float appliedForward;
    private static float appliedSideways;
    private static boolean appliedJump;
    private static boolean appliedSneak;
    private static boolean appliedSprint;
    private static Field vecX;
    private static Field vecY;
    private static Field vecZ;
    private static Method getX;
    private static Method getY;
    private static Method getZ;
    private static Method getDeltaMovement;
    private static Method getYRot;
    private static Method getXRot;
    private static Method onGround;
    private static Method isInWater;
    private static Method isInLava;
    private static Method isFallFlying;
    private static Method getFallFlyingTicks;
    private static Method livingIsSleeping;
    private static Method isSwimming;
    private static Method isPassenger;
    private static Method getBbWidth;
    private static Method getBbHeight;
    private static Method setYRot;
    private static Method setXRot;
    private static Method getGravity;
    private static Method maxUpStep;
    private static Method getBlockPosBelow;
    private static Method getAttributeValue;
    private static Method getEffect;
    private static Method getAmplifier;
    private static Method getChunkSource;
    private static Method getChunk;
    private static Method getBlockState;
    private static Method blockStateGetBlock;
    private static Method blockGetFriction;
    private static Method vec3iGetX;
    private static Method vec3iGetY;
    private static Method vec3iGetZ;
    private static Object jumpStrengthAttribute;
    private static Object movementSpeedAttribute;
    private static Object sneakingSpeedAttribute;
    private static Object jumpEffectHolder;
    private static Object chunkStatusFull;
    private static Method getInventory;
    private static Field inventoryItemsField;
    private static Field inventorySelectedField;
    private static Method stackGetItem;
    private static Method stackGetCount;
    private static Method stackIsEmpty;
    private static Object itemRegistry;
    private static Method registryGetKey;
    private static Field gameModeField;
    private static Method gameModeUseItem;
    private static Method gameModeUseItemOn;
    private static Method gameModeAttack;
    private static Object mainHand;
    private static Object offHand;
    private static Method gameModeStartDestroy;
    private static Method gameModeContinueDestroy;
    private static Method gameModeStopDestroy;
    private static Method playerDrop;
    private static Method blockStateIsAir;
    private static boolean breaking;
    private static Object breakPos;
    private static Object breakFace;
    private static int breakTicks;
    private static int breakStartTick;
    private static Object watchBreakPos;
    private static int watchBreakTicks;
    private static Object directionDown, directionUp, directionNorth, directionSouth, directionWest, directionEast;
    private static Constructor<?> blockHitResultCtor;
    private static Constructor<?> vec3Ctor;
    private static Constructor<?> blockPosCtor;
    private static Method levelGetEntity;
    private static Method levelGetDayTime;
    private static Method levelGetRainLevel;
    private static Method levelGetThunderLevel;
    private static Method levelGetDifficulty;
    private static Method levelClockManager;
    private static Method registryGetOrThrow;
    private static Object worldClocksOverworldKey;
    private static Method clockManagerGetInstance;
    private static Method clockInstanceTotalTicks;
    private static boolean envErrorLogged;
    private static Field containerMenuField;
    private static Field containerMenuSlotsField;
    private static Method slotGetItem;
    private static Method closeContainer;
    private static Method setScreen;
    private static boolean maxYInclusive;
    private static Class<?> containerScreenClass;
    private static Class<?> inventoryScreenClass;
    private static java.lang.reflect.Constructor<?> inventoryScreenCtor;
    private static Class<?> inputClass;

    private BridgeHooks() {
    }

    public static void init(String mappingPath) throws IOException {
        try (Reader reader = Files.newBufferedReader(Path.of(mappingPath), StandardCharsets.UTF_8)) {
            MAPPING.load(reader);
        }
        targetClass = required("minecraft.class").replace('.', '/');
        blockSampler = new BlockSampler(MAPPING);
        entitySampler = new EntitySampler(MAPPING);
        tracker = new IncrementalTracker(MAPPING, blockSampler);
        blockSampler.setTracker(tracker);
        targetMethod = required("minecraft.tick");
        runTickMethod = required("minecraft.runTick");
        headless = Boolean.getBoolean("mcai.agent.headless");
        forwardTicks = Integer.getInteger("mcai.agent.forwardTicks", 0);
        logEvery = Math.max(1, Integer.getInteger("mcai.agent.logEvery", 20));
    }

    public static void attachServer(BridgeServer bridgeServer) {
        server = bridgeServer;
    }

    public static String mappingProperty(String key) {
        return MAPPING.getProperty(key);
    }

    public static void markHooksFailed() {
        hooksFailed = true;
        if (tracker != null) {
            tracker.markHooksUnavailable();
        }
    }








    public static void onAddEntityPacket(Object packet) {
        try {
            if (!debugEntityPackets && addEntityGetType == null) return;
            Object type = addEntityGetType == null ? null : addEntityGetType.invoke(packet);
            String typeName = String.valueOf(type);
            boolean villager = typeName.toLowerCase(Locale.ROOT).contains("villager");
            if (!debugEntityPackets && !villager) return;
            Object idValue = addEntityGetId == null ? null : addEntityGetId.invoke(packet);
            System.out.println("MC_AI_AGENT_ADD_ENTITY id=" + idValue
                    + " type=" + typeName
                    + " x=" + (addEntityGetX == null ? "?" : addEntityGetX.invoke(packet))
                    + " y=" + (addEntityGetY == null ? "?" : addEntityGetY.invoke(packet))
                    + " z=" + (addEntityGetZ == null ? "?" : addEntityGetZ.invoke(packet)));
            System.out.flush();
            if (villager && idValue instanceof Number) {
                pendingVillagerAdds.put(((Number) idValue).intValue(), (int) tickCount);
            }
        } catch (Throwable failure) {
            hookError("onAddEntityPacket", failure);
        }
    }

    public static void onRemoveEntitiesPacket(Object packet) {
        try {
            if (!debugEntityPackets || removeEntitiesGetIds == null) return;
            System.out.println("MC_AI_AGENT_REMOVE_ENTITIES ids=" + removeEntitiesGetIds.invoke(packet));
            System.out.flush();
        } catch (Throwable failure) {
            hookError("onRemoveEntitiesPacket", failure);
        }
    }

    public static void onBlockUpdatePacket(Object packet) {
        try {
            if (resolved) {
                tracker.recordBlockPos(blockUpdateGetPos.invoke(packet));
            }
        } catch (Throwable failure) {
            hookError("onBlockUpdatePacket", failure);
        }
    }

    @SuppressWarnings("unchecked")
    public static void onChunkBlocksUpdatePacket(Object packet) {
        try {
            if (resolved) {
                sectionRunUpdates.invoke(packet, (java.util.function.BiConsumer<Object, Object>) (pos, state) ->
                        tracker.recordBlockPos(pos));
            }
        } catch (Throwable failure) {
            hookError("onChunkBlocksUpdatePacket", failure);
        }
    }

    public static void onChunkLoadPacket(Object packet) {
        try {
            if (resolved) {
                tracker.recordChunkLoad((Integer) chunkLoadGetX.invoke(packet), (Integer) chunkLoadGetZ.invoke(packet));
            }
        } catch (Throwable failure) {
            hookError("onChunkLoadPacket", failure);
        }
    }

    public static void onChunkUnloadPacket(Object packet) {
        try {
            if (resolved) {
                Object chunkPos = forgetPosField.get(packet);
                tracker.recordChunkUnload(chunkPosX.getInt(chunkPos), chunkPosZ.getInt(chunkPos));
            }
        } catch (Throwable failure) {
            hookError("onChunkUnloadPacket", failure);
        }
    }

    private static void hookError(String where, Throwable failure) {
        if (tracker != null) {
            tracker.markUnreliable();
        }
        if (errors++ < 5) {
            log("MC_AI_AGENT_HOOK_ERROR " + where + " " + failure);
        }
    }

    public static String targetClass() {
        return targetClass;
    }

    public static String targetMethod() {
        return targetMethod;
    }

    public static String runTickMethod() {
        return runTickMethod;
    }

    public static boolean headless() {
        return headless;
    }

    /** Called from the transformed runTick before the render section; true means skip rendering this frame. */
    public static boolean skipRender() {
        // Keep normal rendering until the world is joined: resource reload / quick play completion
        // in 1.21.1 is driven from the render path, so skipping it during startup would stall loading.
        if (!headless || !renderSkipActive) {
            return false;
        }
        skippedRenderCalls++;
        if (skippedRenderCalls % 60 == 0) {
            log("MC_AI_AGENT_RENDER_SKIPPED count=" + skippedRenderCalls);
        }
        try {
            // Without frame pacing (vsync) the run loop would spin; a small sleep keeps CPU bounded.
            Thread.sleep(2L);
        } catch (InterruptedException e) {
            Thread.currentThread().interrupt();
        }
        return true;
    }

    /** Called at the start of the mapped client tick method with the Minecraft client instance. */
    public static void onClientTick(Object client) {
        activeClient = client;
        try {
            tickCount++;
            resolve(client.getClass());
            Object currentLevel = levelField.get(client);
            updateWorld(currentLevel);
            if (server != null && server.connections() != lastConnections) {
                lastConnections = server.connections();
                // A probe/client may close its socket immediately after sending release_input;
                // if that command was not processed, held keys would keep the player walking
                // between long-running probe rounds. Always release synthetic input on any
                // connection-count change (disconnect/reconnect).
                if (inputOn) {
                    Object connectedPlayer = playerField.get(client);
                    if (connectedPlayer != null) {
                        restoreInput(connectedPlayer);
                    } else {
                        inputOn = false;
                        originalInput = null;
                    }
                }
                if (currentLevel != null) {
                    sendWorldState();
                }
            }
            if (!pendingVillagerAdds.isEmpty() && levelGetEntityForDiag != null) {
                java.util.Iterator<java.util.Map.Entry<Integer, Integer>> it = pendingVillagerAdds.entrySet().iterator();
                while (it.hasNext()) {
                    java.util.Map.Entry<Integer, Integer> entry = it.next();
                    if ((int) tickCount - entry.getValue() >= 3) {
                        Object found = null;
                        try {
                            Object lvl = levelField.get(client);
                            if (lvl != null) found = levelGetEntityForDiag.invoke(lvl, entry.getKey());
                        } catch (Throwable failure) {
                            log("MC_AI_AGENT_ADD_ENTITY_AFTER_ERROR " + failure);
                        }
                        System.out.println("MC_AI_AGENT_ADD_ENTITY_AFTER id=" + entry.getKey()
                                + " exists=" + (found != null)
                                + " class=" + (found == null ? "null" : found.getClass().getName()));
                        System.out.flush();
                        it.remove();
                    }
                }
            }
            Object player = playerField.get(client);
            if (player == null) {
                if (inputOn) {
                    inputOn = false;
                    originalInput = null;
                }
                if (tickCount % logEvery == 0) {
                    log("MC_AI_AGENT_TICK tick=" + tickCount + " player=null");
                }
                return;
            }
            boolean screenOpen = screenOf(client) != null;
            if (headless && !screenOpen) {
                renderSkipActive = true;
            }
            double x = ((Number) getX.invoke(player)).doubleValue();
            double y = ((Number) getY.invoke(player)).doubleValue();
            double z = ((Number) getZ.invoke(player)).doubleValue();
            Object motion = getDeltaMovement.invoke(player);
            double vx = ((Number) vecX.get(motion)).doubleValue();
            double vy = ((Number) vecY.get(motion)).doubleValue();
            double vz = ((Number) vecZ.get(motion)).doubleValue();
            double yaw = ((Number) getYRot.invoke(player)).doubleValue();
            double pitch = ((Number) getXRot.invoke(player)).doubleValue();
            boolean ground = (Boolean) onGround.invoke(player);
            double width = ((Number) getBbWidth.invoke(player)).doubleValue();
            double height = ((Number) getBbHeight.invoke(player)).doubleValue();
            boolean inWater = (Boolean) isInWater.invoke(player);
            boolean inLava = (Boolean) isInLava.invoke(player);
            boolean flying = (Boolean) isFallFlying.invoke(player);
            boolean swimming = (Boolean) isSwimming.invoke(player);
            boolean passenger = (Boolean) isPassenger.invoke(player);
            boolean sneaking = (Boolean) isCrouching.invoke(player);
            boolean sprinting = (Boolean) isSprinting.invoke(player);
            double eyeHeight = ((Number) getEyeHeight.invoke(player)).doubleValue();
            double[] motionParams = currentLevel == null ? null : sampleMotion(currentLevel, player);

            // While a screen is open the AI must not drive the player: only release_input is
            // honoured (so an injected Input can never keep walking through a pause/loading
            // screen); other commands are discarded instead of queued.
            if (!screenOpen) {
                processCommands(client, player);
                tickBlockBreak(client, currentLevel, player);
                watchBreakRevert(currentLevel);
                if (holdUseTicks > 0) {
                    try {
                        Object gameMode = gameModeField.get(client);
                        // A single useItem call starts the vanilla use action; the server/client
                        // finish the 32-tick use over subsequent ticks without resending the packet
                        // (resending every tick restarted consumption in the real-client probe).
                        if (holdUseCount == 0 && gameMode != null && holdUseHand != null) {
                            syncCarriedSlot(client);
                            setHoldKey(client, true);
                            if (startUseItem != null) {
                                // Same entry point as the vanilla right-click key: selects the
                                // looked-at target, sends the use packet, swings and starts item use.
                                log("MC_AI_AGENT_USE_STATE before tick=" + tickCount
                                        + " destroying=" + safeBool(gameModeIsDestroying, gameMode)
                                        + " handsBusy=" + safeBool(localPlayerIsHandsBusy, player)
                                        + " using=" + safeBool(localPlayerIsUsingItem, player)
                                        + " remaining=" + safeInt(localPlayerUseRemaining, player)
                                        + " hit=" + (hitResultField == null ? "?" : String.valueOf(hitResultField.get(client))));
                                startUseItem.invoke(client);
                                log("MC_AI_AGENT_USE_STATE after tick=" + tickCount
                                        + " destroying=" + safeBool(gameModeIsDestroying, gameMode)
                                        + " using=" + safeBool(localPlayerIsUsingItem, player)
                                        + " remaining=" + safeInt(localPlayerUseRemaining, player));
                            } else {
                                gameModeUseItem.invoke(gameMode, player, holdUseHand);
                                if (localPlayerStartUsing != null) {
                                    localPlayerStartUsing.invoke(player, holdUseHand);
                                }
                            }
                            holdUseCount++;
                        }
                    } catch (Throwable failure) {
                        log("MC_AI_AGENT_USE_HOLD_ERROR " + failure);
                        abortHeldUse(client, player, String.valueOf(failure), "INTERNAL_ERROR");
                    }
                    if (holdUseTicks > 0) holdUseTicks--;
                    if (holdUseTicks == 0) {
                        setHoldKey(client, false);
                        try {
                            Object gmRelease = gameModeField.get(client);
                            if (gameModeReleaseUsing != null && gmRelease != null) {
                                // Directly send the vanilla release-use packet + local release:
                                // relying on the key-up poll can be missed under headless/lag,
                                // leaving bows charged forever with no server arrow.
                                gameModeReleaseUsing.invoke(gmRelease, player);
                                log("MC_AI_AGENT_USE_RELEASE tick=" + tickCount + " hand=" + holdUseHand);
                            }
                        } catch (Throwable failure) {
                            log("MC_AI_AGENT_USE_RELEASE_ERROR " + failure);
                        }
                        log("MC_AI_AGENT_USE_HOLD_DONE tick=" + tickCount + " calls=" + holdUseCount
                                + " using=" + safeBool(localPlayerIsUsingItem, player)
                                + " remaining=" + safeInt(localPlayerUseRemaining, player));
                        if (!holdUseRequestId.isEmpty()) {
                            JsonObject done = new JsonObject();
                            done.addProperty("requestId", holdUseRequestId);
                            JsonObject delta = new JsonObject();
                            delta.addProperty("calls", holdUseCount);
                            delta.addProperty("using", safeBool(localPlayerIsUsingItem, player));
                            sendActionResult(done, holdUseActionName, "COMPLETED", 0,
                                    "held use finished calls=" + holdUseCount, "", delta);
                            holdUseRequestId = "";
                            holdUseActionName = "action_use_hold";
                        }
                        holdUseCount = 0;
                        holdUseHand = null;
                    }
                }
            } else {
                if (holdUseTicks > 0 || !holdUseRequestId.isEmpty()) {
                    abortHeldUse(client, player, "screen opened during held use", "CANCELLED");
                    log("MC_AI_AGENT_USE_HOLD_ABORTED tick=" + tickCount + " reason=screen-open");
                }
                if (breaking || (activeBreakRequestId != null && !activeBreakRequestId.isEmpty())) {
                    cancelActiveBreak(client, "screen opened during block break", "CANCELLED");
                    log("MC_AI_AGENT_BREAK_ABORTED tick=" + tickCount + " reason=screen-open");
                }
                releaseWhileScreenOpen(client, player);
            }
            Object screen = screenOf(client);
            String screenName = screen == null ? "" : screenName(screen);
            if (!screenName.equals(lastScreenName)) {
                lastScreenName = screenName;
                if (!screenName.isEmpty()) {
                    log("MC_AI_AGENT_SCREEN " + lastScreenName + " tick=" + tickCount);
                }
            }

            if (forwardTicks > 0 && !inputOn && screenOpen) {
                eligibleTicks = 0;
            } else if (forwardTicks > 0 && !inputOn && ground && ++eligibleTicks >= 5) {
                startX = x;
                startY = y;
                startZ = z;
                installInput(player, 1.0f, 0.0f, false);
                inputStartTick = tickCount;
                log("MC_AI_AGENT_INPUT_ON tick=" + tickCount + " pos=" + fmt(x, y, z));
            } else if (inputOn && forwardTicks > 0 && tickCount - inputStartTick >= forwardTicks) {
                restoreInput(player);
                log("MC_AI_AGENT_INPUT_OFF tick=" + tickCount + " pos=" + fmt(x, y, z)
                        + " moved=" + fmt(x - startX, y - startY, z - startZ));
            }

            if (currentLevel != null) {
                tracker.flush(currentLevel, server, worldToken, dimension, tickCount, server.droppedOutbound(),
                        client.getClass().getClassLoader());
            }
            sendPlayerState(x, y, z, vx, vy, vz, yaw, pitch, ground, !screenOpen,
                    width, height, inWater, inLava, flying, swimming, passenger,
                    sneaking, sprinting, eyeHeight, motionParams, player);

            if (tickCount % logEvery == 0) {
                log("MC_AI_AGENT_TICK tick=" + tickCount + " pos=" + fmt(x, y, z) + " vel=" + fmt(vx, vy, vz)
                        + " yaw=" + fmt1(yaw) + " pitch=" + fmt1(pitch) + " onGround=" + ground);
            }
        } catch (Throwable failure) {
            if (errors++ < 5) {
                log("MC_AI_AGENT_HOOK_ERROR " + failure);
            }
        }
    }

    private static String lastScreenName = "";
    private static long lastConnections;

    /** Hold/release the vanilla use key so handleKeybinds does not cancel an item use action. */
    private static void setHoldKey(Object client, boolean down) {
        try {
            if (optionsField == null || optionsKeyUseField == null || keyMappingSetDown == null) {
                return;
            }
            Object options = optionsField.get(client);
            if (options == null) return;
            Object keyUse = optionsKeyUseField.get(options);
            if (keyUse == null) return;
            holdKeyUse = keyUse;
            keyMappingSetDown.invoke(keyUse, down);
        } catch (Throwable failure) {
            log("MC_AI_AGENT_USE_KEY_ERROR " + failure);
        }
    }

    /** Push the client-selected hotbar slot to the server and make the vanilla tracker resend it. */
    private static void syncCarriedSlot(Object client) {
        try {
            Object gameMode = gameModeField.get(client);
            if (gameMode == null) return;
            if (gameModeCarriedIndexField != null) {
                gameModeCarriedIndexField.setInt(gameMode, -1);
            }
            if (gameModeEnsureCarried != null) {
                gameModeEnsureCarried.invoke(gameMode);
            }
        } catch (Throwable failure) {
            log("MC_AI_AGENT_CARRIED_SLOT_ERROR " + failure);
        }
    }

    private static int componentDiagCount = 0;

    private static void addSlotComponents(JsonObject entry, Object stack) {
        if (stack == null) return;
        try {
            JsonObject components = new JsonObject();
            try {
                if (itemStackGetDamage != null && itemStackGetMaxDamage != null) {
                    int maxDamage = ((Number) itemStackGetMaxDamage.invoke(stack)).intValue();
                    int damage = ((Number) itemStackGetDamage.invoke(stack)).intValue();
                    if (maxDamage > 0 || damage > 0) {
                        if (damage >= 0) components.addProperty("damage", damage);
                        if (maxDamage >= 0) components.addProperty("maxDamage", maxDamage);
                    }
                }
            } catch (Throwable damageFailure) {
                log("MC_AI_AGENT_COMPONENT_DAMAGE_ERROR " + damageFailure);
            }
            try {
                if (itemStackGetEnchantments != null && itemEnchantmentsEntrySet != null
                        && enchantmentDescription != null && holderValue != null && componentGetString != null) {
                    Object enchants = itemStackGetEnchantments.invoke(stack);
                    if (enchants != null) {
                        JsonObject map = new JsonObject();
                        for (Object element : (Iterable<?>) itemEnchantmentsEntrySet.invoke(enchants)) {
                            java.util.Map.Entry<?, ?> e = (java.util.Map.Entry<?, ?>) element;
                            Object holder = e.getKey();
                            if (holder == null) continue;
                            Object enchantment = holderValue.invoke(holder);
                            Object description = enchantmentDescription.invoke(enchantment);
                            String name = String.valueOf(componentGetString.invoke(description));
                            map.addProperty(name, ((Number) e.getValue()).intValue());
                        }
                        if (map.size() > 0) components.add("enchantments", map);
                    }
                }
                if (itemStackGetComponents != null && dataComponentMapGet != null
                        && customNameComponentType != null && componentGetString != null) {
                    Object comps = itemStackGetComponents.invoke(stack);
                    if (comps != null) {
                        Object custom = dataComponentMapGet.invoke(comps, customNameComponentType);
                        if (custom != null) {
                            components.addProperty("customName", String.valueOf(componentGetString.invoke(custom)));
                        }
                    }
                }
            } catch (Throwable failure) {
                log("MC_AI_AGENT_COMPONENT_ERROR " + failure);
            }
            if (components.size() > 0) entry.add("components", components);
            if (componentDiagCount++ < 4) {
                log("MC_AI_AGENT_COMPONENT_DIAG methods damage=" + (itemStackGetDamage != null)
                        + " max=" + (itemStackGetMaxDamage != null)
                        + " ench=" + (itemStackGetEnchantments != null && itemEnchantmentsEntrySet != null
                        && enchantmentDescription != null && holderValue != null && componentGetString != null)
                        + " components=" + components.toString());
            }
        } catch (Throwable failure) {
            log("MC_AI_AGENT_COMPONENT_OUTER_ERROR " + failure);
        }
    }

    private static String blockId(Object state) {
        try {
            Object block = blockStateGetBlock.invoke(state);
            Object key = registryGetKey.invoke(blockRegistry, block);
            return String.valueOf(key);
        } catch (Throwable failure) {
            return "";
        }
    }

    private static int blockPosY(Object pos) throws Exception {
        return (Integer) vec3iGetY.invoke(pos);
    }

    private static String safeBool(Method method, Object target) {
        if (method == null) return "?";
        try {
            return String.valueOf(method.invoke(target));
        } catch (Throwable failure) {
            return "ERR";
        }
    }

    private static String safeInt(Method method, Object target) {
        if (method == null) return "?";
        try {
            return String.valueOf(method.invoke(target));
        } catch (Throwable failure) {
            return "ERR";
        }
    }

    private static void sendActionResult(JsonObject command, String action, String status, int ticks,
                                       String reason, String errorCode, JsonObject stateDelta) {
        if (server == null || command == null || !command.has("requestId")) {
            return;
        }
        String requestId = command.get("requestId").getAsString();
        if (requestId == null || requestId.isEmpty()) {
            return;
        }
        JsonObject result = ActionReceipts.result(requestId, action, status, ticks,
                reason, errorCode, stateDelta);
        try {
            server.send(result);
        } catch (Throwable failure) {
            log("MC_AI_AGENT_ACTION_RESULT_ERROR " + failure);
        }
        if (outerOperationRequestId != null && outerOperationRequestId.equals(requestId)) {
            if ("COMPLETED".equals(status)) {
                sendOperationResult(requestId, outerOperationName, "VERIFIED", true,
                        reason == null ? "" : reason, null, stateDelta);
                clearOuterOperation();
            } else if ("FAILED".equals(status) || "CANCELLED".equals(status)) {
                String code = errorCode == null || errorCode.isEmpty() ? "ACTION_FAILED" : errorCode;
                sendOperationResult(requestId, outerOperationName, "FAILED", false,
                        reason == null ? "" : reason, operationError(code, reason), stateDelta);
                clearOuterOperation();
            } else if ("REJECTED".equals(status)) {
                boolean unsupported = "UNSUPPORTED".equals(errorCode) || "NOT_IMPLEMENTED".equals(errorCode);
                String code = errorCode == null || errorCode.isEmpty() ? "REJECTED" : errorCode;
                sendOperationResult(requestId, outerOperationName, unsupported ? "UNSUPPORTED" : "FAILED",
                        false, reason == null ? "" : reason, operationError(code, reason), stateDelta);
                clearOuterOperation();
            }
        }
    }

    private static JsonObject blockDeltaEvidence(Object state) {
        JsonObject delta = new JsonObject();
        if (breakBeforeBlockId != null && !breakBeforeBlockId.isEmpty()) {
            delta.addProperty("beforeBlockId", breakBeforeBlockId);
        }
        if (state != null) {
            try {
                delta.addProperty("afterBlockId", blockId(state));
            } catch (Throwable ignored) {
                // best effort
            }
        }
        if (breakPos != null) {
            try {
                JsonObject posJson = new JsonObject();
                posJson.addProperty("x", (Integer) vec3iGetX.invoke(breakPos));
                posJson.addProperty("y", blockPosY(breakPos));
                posJson.addProperty("z", (Integer) vec3iGetZ.invoke(breakPos));
                delta.add("pos", posJson);
            } catch (Throwable ignored) {
                // pos evidence is best-effort
            }
        }
        return delta;
    }

    /** Stops an in-flight block break, emits its terminal result, and clears all break state. */
    private static String cancelActiveBreak(Object client, String reason, String errorCode) {
        String req = activeBreakRequestId == null ? "" : activeBreakRequestId;
        String action = activeBreakAction == null || activeBreakAction.isEmpty()
                ? "action_break" : activeBreakAction;
        JsonObject delta = new JsonObject();
        try {
            Object gameMode = gameModeField.get(client);
            if (gameMode != null && gameModeStopDestroy != null) gameModeStopDestroy.invoke(gameMode);
        } catch (Throwable ignored) {
            // best-effort abort
        }
        Object level = null;
        try {
            level = levelField.get(client);
        } catch (Throwable ignored) {
        }
        Object state = null;
        if (level != null && breakPos != null) {
            try {
                state = getBlockState.invoke(level, breakPos);
            } catch (Throwable ignored) {
            }
        }
        delta = blockDeltaEvidence(state);
        int elapsed = breakStartTick > 0 ? (int) Math.max(0L, tickCount - breakStartTick) : 0;
        breaking = false;
        breakPos = null;
        breakFace = null;
        breakTicks = 0;
        activeBreakRequestId = null;
        activeBreakAction = "";
        breakBeforeBlockId = "";
        if (!req.isEmpty()) {
            JsonObject cmd = new JsonObject();
            cmd.addProperty("requestId", req);
            sendActionResult(cmd, action, "FAILED", elapsed, reason, errorCode, delta);
        }
        return req;
    }

    private static JsonObject heldUseDelta(Object player) {
        JsonObject delta = new JsonObject();
        delta.addProperty("calls", holdUseCount);
        String using = "false";
        if (player != null && localPlayerIsUsingItem != null) {
            using = safeBool(localPlayerIsUsingItem, player);
        }
        delta.addProperty("using", using);
        delta.addProperty("released", true);
        return delta;
    }

    /** Releases the synthetic use key/use state, emits the hold terminal result and clears it. */
    private static String abortHeldUse(Object client, Object player, String reason, String errorCode) {
        String req = holdUseRequestId == null ? "" : holdUseRequestId;
        String action = holdUseActionName == null || holdUseActionName.isEmpty()
                ? "action_use_hold" : holdUseActionName;
        JsonObject delta = heldUseDelta(player);
        try {
            setHoldKey(client, false);
        } catch (Throwable ignored) {
        }
        try {
            Object gm = gameModeField.get(client);
            if (gameModeReleaseUsing != null && gm != null) {
                gameModeReleaseUsing.invoke(gm, player);
            }
        } catch (Throwable ignored) {
            // best-effort release
        }
        holdUseTicks = 0;
        holdUseCount = 0;
        holdUseHand = null;
        holdUseRequestId = "";
        holdUseActionName = "action_use_hold";
        if (!req.isEmpty()) {
            JsonObject cmd = new JsonObject();
            cmd.addProperty("requestId", req);
            sendActionResult(cmd, action, "FAILED", 0, reason, errorCode, delta);
        }
        return req;
    }

    private static void clearOuterOperation() {
        outerOperationRequestId = "";
        outerOperationName = "";
    }

    private static JsonObject operationError(String code, String message) {
        JsonObject error = new JsonObject();
        error.addProperty("code", code == null || code.isEmpty() ? "ACTION_FAILED" : code);
        error.addProperty("message", message == null ? "" : message);
        error.addProperty("retryable", false);
        error.addProperty("reason", operationErrorReason(code));
        return error;
    }

    private static String operationErrorReason(String code) {
        if (code == null) return "ACTION_FAILED";
        return switch (code) {
            case "UNSUPPORTED", "NOT_IMPLEMENTED" -> "NOT_IMPLEMENTED";
            case "INVALID_ARGUMENT" -> "INVALID_ARGUMENT";
            case "TIMEOUT" -> "TIMEOUT";
            case "NOT_VERIFIED" -> "NOT_VERIFIED";
            case "ENVIRONMENT_MISSING" -> "ENVIRONMENT_MISSING";
            case "VERSION_UNSUPPORTED" -> "VERSION_UNSUPPORTED";
            case "LOADER_UNSUPPORTED" -> "LOADER_UNSUPPORTED";
            case "DISABLED_BY_CONFIGURATION" -> "DISABLED_BY_CONFIGURATION";
            case "PROTOCOL_UNSUPPORTED" -> "PROTOCOL_UNSUPPORTED";
            case "INTERNAL_ERROR" -> "INTERNAL_ERROR";
            default -> "ACTION_FAILED";
        };
    }

    private static void sendOperationResult(String requestId, String operation, String state, boolean verified,
                                            String detail, JsonObject error, JsonObject observation) {
        if (server == null || requestId == null || requestId.isEmpty()) return;
        JsonObject result = new JsonObject();
        result.addProperty("type", "operation_result");
        result.addProperty("requestId", requestId);
        result.addProperty("operation", operation);
        result.addProperty("state", state);
        result.addProperty("verified", verified);
        result.addProperty("detail", detail == null ? "" : detail);
        if (error != null) result.add("error", error);
        result.add("observation", observation == null ? new JsonObject() : observation.deepCopy());
        result.addProperty("tick", tickCount);
        try {
            server.send(result);
        } catch (Throwable failure) {
            log("MC_AI_AGENT_OPERATION_RESULT_ERROR " + failure);
        }
    }

    private static JsonObject capabilitySnapshot() {
        String version = System.getProperty("mcai.agent.gameVersion", "unknown");
        JsonObject snapshot = new JsonObject();
        snapshot.addProperty("type", "capabilities_snapshot");
        snapshot.addProperty("version", version);
        snapshot.addProperty("adapterId", "mcai.vanilla." + version);
        snapshot.addProperty("loader", "vanilla");
        JsonArray caps = new JsonArray();
        String[] available = {
                "player.state", "inventory", "world.blocks", "world.entities", "player.movement", "player.look",
                "block.break", "block.place", "item.use", "item.drop", "container", "entity.attack",
                "entity.interact", "inventory.move", "inventory.equip", "inventory.hotbar_equip",
                "action_break", "select_slot", "action_drop", "click_container_slot", "inventory_move",
                "inventory_equip", "action_interact", "action_use", "action_attack", "action_use_hold",
                "client.world_join", "capability.discovery", "execution.results",
                "click_menu_button", "anvil_rename",
                "player.survival", "fishing", "enchanting", "anvil", "bow", "golden_apple",
                "fishing.bite", "vehicle.mount", "grindstone", "stonecutter", "loom",
                "villager.trades", "trade.select"
        };
        for (String id : available) {
            JsonObject cap = new JsonObject();
            cap.addProperty("id", id);
            cap.addProperty("availability", "AVAILABLE");
            cap.addProperty("detail", "mc-ai bridge agent protocol 1.0");
            cap.add("degradations", new JsonArray());
            cap.add("error", com.google.gson.JsonNull.INSTANCE);
            caps.add(cap);
        }
        for (String id : new String[]{"crafting", "item.pickup"}) {
            JsonObject cap = new JsonObject();
            cap.addProperty("id", id);
            cap.addProperty("availability", "UNAVAILABLE");
            cap.addProperty("detail", "not implemented as a first-class agent operation");
            cap.add("degradations", new JsonArray());
            cap.add("error", operationError("NOT_IMPLEMENTED", "not implemented as a first-class agent operation"));
            caps.add(cap);
        }
        snapshot.add("capabilities", caps);
        return snapshot;
    }

    private static void handleCapabilityRequest(JsonObject command) {
        JsonObject snapshot = capabilitySnapshot();
        if (command.has("requestId")) snapshot.addProperty("requestId", command.get("requestId").getAsString());
        try {
            server.send(snapshot);
        } catch (Throwable failure) {
            log("MC_AI_AGENT_CAPABILITY_ERROR " + failure);
        }
    }

    private static String wireOperationName(String operation) {
        if (operation == null) return "";
        return switch (operation) {
            case "block.break" -> "action_break";
            case "block.place" -> "action_use";
            case "item.use" -> "action_use";
            case "item.drop" -> "action_drop";
            case "entity.attack" -> "action_attack";
            case "entity.interact" -> "action_interact";
            case "inventory.move" -> "inventory_move";
            case "inventory.equip" -> "inventory_equip";
            case "inventory.hotbar_equip" -> "select_slot";
            default -> operation;
        };
    }

    private static void handleOperationRequest(Object client, Object player, JsonObject command) {
        String requestId = command.has("requestId") ? command.get("requestId").getAsString() : "";
        String operation = command.has("operation") ? command.get("operation").getAsString() : "";
        JsonObject arguments = command.has("arguments") && command.get("arguments").isJsonObject()
                ? command.getAsJsonObject("arguments") : new JsonObject();
        if (requestId.isEmpty() || operation.isEmpty()) {
            sendOperationResult(requestId, operation, "FAILED", false, "requestId/operation required",
                    operationError("INVALID_ARGUMENT", "requestId/operation required"), new JsonObject());
            return;
        }
        if ("capability.discovery".equals(operation)) {
            JsonObject observation = capabilitySnapshot();
            sendOperationResult(requestId, operation, "VERIFIED", true, "capabilities", null, observation);
            return;
        }
        if ("player.state".equals(operation)) {
            sendOperationResult(requestId, operation, "VERIFIED", true, "latest player_state", null,
                    lastPlayerStateJson);
            return;
        }
        if ("villager.trades".equals(operation)) {
            try {
                Object menu = containerMenuField == null ? null : containerMenuField.get(activeClientPlayer());
                if (menu == null || merchantMenuClass == null || !merchantMenuClass.isInstance(menu)) {
                    sendOperationResult(requestId, operation, "UNSUPPORTED", false,
                            "no villager trading menu", operationError("NOT_APPLICABLE",
                                    "no villager trading menu is open"), new JsonObject());
                    return;
                }
                JsonObject observation = buildVillagerTrades(menu, activeClientPlayer());
                sendOperationResult(requestId, operation, "VERIFIED", true,
                        "villager offers from open trading menu", null, observation);
            } catch (Throwable failure) {
                sendOperationResult(requestId, operation, "UNSUPPORTED", false,
                        "villager trades unavailable: " + failure,
                        operationError("NOT_APPLICABLE", String.valueOf(failure)), new JsonObject());
            }
            return;
        }
        if ("player.experience".equals(operation)) {
            JsonObject observation = new JsonObject();
            if (lastPlayerStateJson.has("experienceLevel")) {
                observation.addProperty("experienceLevel", lastPlayerStateJson.get("experienceLevel").getAsInt());
            }
            if (lastPlayerStateJson.has("experienceProgress")) {
                observation.addProperty("experienceProgress", lastPlayerStateJson.get("experienceProgress").getAsFloat());
            }
            if (lastPlayerStateJson.has("totalExperience")) {
                observation.addProperty("totalExperience", lastPlayerStateJson.get("totalExperience").getAsInt());
            }
            if (lastPlayerStateJson.has("foodLevel")) {
                observation.addProperty("foodLevel", lastPlayerStateJson.get("foodLevel").getAsInt());
            }
            if (lastPlayerStateJson.has("saturation")) {
                observation.addProperty("saturation", lastPlayerStateJson.get("saturation").getAsFloat());
            }
            if (observation.size() == 0) {
                sendOperationResult(requestId, operation, "UNSUPPORTED", false,
                        "experience fields absent from player_state",
                        operationError("NOT_VERIFIED", "experience fields absent from player_state"),
                        new JsonObject());
            } else {
                sendOperationResult(requestId, operation, "VERIFIED", true, "experience fields observed",
                        null, observation);
            }
            return;
        }
        if ("inventory".equals(operation)) {
            sendOperationResult(requestId, operation, "VERIFIED", true, "inventory snapshot", null,
                    inventorySnapshotObject(player, requestId));
            return;
        }
        if ("container".equals(operation)) {
            sendOperationResult(requestId, operation, "VERIFIED", true, "container snapshot", null,
                    containerSnapshotObject(player, arguments, requestId));
            return;
        }
        if ("item.pickup".equals(operation)) {
            sendOperationResult(requestId, operation, "UNSUPPORTED", false,
                    "control side verifies pickup through inventory", operationError("UNSUPPORTED", "pickup is verified by controller"),
                    new JsonObject());
            return;
        }
        if ("world.blocks".equals(operation) || "world.entities".equals(operation)) {
            JsonObject direct = arguments.deepCopy();
            direct.addProperty("type", "world.blocks".equals(operation) ? "request_blocks" : "request_entities");
            direct.addProperty("requestId", requestId);
            direct.addProperty("operationRequest", operation);
            SYNTHETIC_COMMANDS.addLast(direct);
            return;
        }
        String wire = wireOperationName(operation);
        if (!wire.startsWith("action_") && !wire.equals("select_slot") && !wire.equals("click_container_slot")
                && !wire.equals("inventory_move") && !wire.equals("inventory_equip")
                && !wire.equals("move_item") && !wire.equals("request_inventory")
                && !wire.equals("request_container") && !wire.equals("click_menu_button")
                && !wire.equals("anvil_rename") && !wire.equals("player.respawn")
                && !wire.equals("respawn_player") && !wire.equals("shield.block")
                && !wire.equals("shield_block") && !wire.equals("game.mode")
                && !wire.equals("set_game_mode") && !wire.equals("trade.select")
                && !wire.equals("trade_select") && !wire.equals("beacon.effect")
                && !wire.equals("beacon_effect") && !wire.equals("elytra.fly")
                && !wire.equals("elytra_fly")) {
            sendOperationResult(requestId, operation, "UNSUPPORTED", false,
                    "unknown operation: " + operation, operationError("NOT_IMPLEMENTED", "unknown operation"),
                    new JsonObject());
            return;
        }
        JsonObject direct = arguments.deepCopy();
        direct.addProperty("type", wire);
        direct.addProperty("requestId", requestId);
        outerOperationRequestId = requestId;
        outerOperationName = operation;
        SYNTHETIC_COMMANDS.addLast(direct);
    }

    private static JsonObject inventorySnapshotObject(Object player, String requestId) {
        try {
            Object inventory = getInventory.invoke(player);
            Object items = inventoryItemsField.get(inventory);
            int selected = inventorySelectedField.getInt(inventory);
            JsonArray slots = new JsonArray();
            int index = 0;
            for (Object stack : (Iterable<?>) items) {
                if (stack != null && !(Boolean) stackIsEmpty.invoke(stack)) {
                    Object item = stackGetItem.invoke(stack);
                    Object key = registryGetKey.invoke(itemRegistry, item);
                    JsonObject entry = new JsonObject();
                    entry.addProperty("slot", index);
                    entry.addProperty("itemId", String.valueOf(key));
                    entry.addProperty("count", ((Number) stackGetCount.invoke(stack)).intValue());
                    addSlotComponents(entry, stack);
                    slots.add(entry);
                }
                index++;
            }
            JsonObject snapshot = new JsonObject();
            snapshot.addProperty("type", "inventory_snapshot");
            snapshot.addProperty("requestId", requestId);
            snapshot.addProperty("selectedSlot", selected);
            snapshot.add("slots", slots);
            return snapshot;
        } catch (Throwable failure) {
            return new JsonObject();
        }
    }

    private static JsonObject containerSnapshotObject(Object player, JsonObject command, String requestId) {
        try {
            Object menu = containerMenuField.get(player);
            JsonArray slots = new JsonArray();
            int size = 0;
            if (menu != null) {
                Object slotList = containerMenuSlotsField.get(menu);
                int index = 0;
                for (Object slot : (Iterable<?>) slotList) {
                    if (slot != null) {
                        Object stack = slotGetItem.invoke(slot);
                        if (stack != null && !(Boolean) stackIsEmpty.invoke(stack)) {
                            Object item = stackGetItem.invoke(stack);
                            Object key = registryGetKey.invoke(itemRegistry, item);
                            JsonObject entry = new JsonObject();
                            entry.addProperty("slot", index);
                            entry.addProperty("itemId", String.valueOf(key));
                            entry.addProperty("count", ((Number) stackGetCount.invoke(stack)).intValue());
                            addSlotComponents(entry, stack);
                            slots.add(entry);
                        }
                    }
                    index++;
                }
                size = index;
            }
            JsonObject snapshot = new JsonObject();
            snapshot.addProperty("type", "container_snapshot");
            snapshot.addProperty("requestId", requestId);
            snapshot.addProperty("size", size);
            if (menu != null && containerMenuIdField != null) {
                snapshot.addProperty("containerId", containerMenuIdField.getInt(menu));
            }
            appendEnchantOptions(snapshot, menu);
            snapshot.add("slots", slots);
            return snapshot;
        } catch (Throwable failure) {
            return new JsonObject();
        }
    }

    private static JsonObject containerSlotEvidence(Object menu, int slotId) throws Exception {
        JsonObject evidence = new JsonObject();
        evidence.addProperty("slot", slotId);
        if (menu == null || slotId < 0) {
            evidence.addProperty("itemId", "");
            evidence.addProperty("count", 0);
            return evidence;
        }
        Object slotList = containerMenuSlotsField.get(menu);
        Object foundSlot = null;
        int index = 0;
        for (Object slot : (Iterable<?>) slotList) {
            if (index == slotId) { foundSlot = slot; break; }
            index++;
        }
        if (foundSlot == null) {
            evidence.addProperty("itemId", "");
            evidence.addProperty("count", 0);
            return evidence;
        }
        Object stack = slotGetItem.invoke(foundSlot);
        if (stack == null || (Boolean) stackIsEmpty.invoke(stack)) {
            evidence.addProperty("itemId", "");
            evidence.addProperty("count", 0);
            return evidence;
        }
        Object item = stackGetItem.invoke(stack);
        Object key = registryGetKey.invoke(itemRegistry, item);
        evidence.addProperty("itemId", String.valueOf(key));
        evidence.addProperty("count", ((Number) stackGetCount.invoke(stack)).intValue());
        return evidence;
    }

    private static void clickContainerSlot(Object client, Object player, JsonObject command, String actionName,
                                           int slot, int button, Object clickValue, String clickTypeName) throws Exception {
        if (gameModeClick == null || clickValue == null) {
            sendActionResult(command, actionName, "REJECTED", 0,
                    "no mapped container click method", "UNSUPPORTED", new JsonObject());
            return;
        }
        if (slot < 0 || slot > 255) {
            sendActionResult(command, actionName, "REJECTED", 0,
                    "slot out of range", "INVALID_ARGUMENT", new JsonObject());
            return;
        }
        Object menu = containerMenuField.get(player);
        int containerId = menu != null && containerMenuIdField != null ? containerMenuIdField.getInt(menu) : 0;
        JsonObject beforeEvidence = containerSlotEvidence(menu, slot);
        gameModeClick.invoke(gameModeField.get(client), containerId, slot, button, clickValue, player);
        JsonObject afterEvidence = containerSlotEvidence(menu, slot);
        JsonObject delta = new JsonObject();
        JsonObject containerDelta = new JsonObject();
        containerDelta.addProperty("slot", slot);
        containerDelta.addProperty("beforeItemId", beforeEvidence.get("itemId").getAsString());
        containerDelta.addProperty("afterItemId", afterEvidence.get("itemId").getAsString());
        containerDelta.addProperty("beforeCount", beforeEvidence.get("count").getAsInt());
        containerDelta.addProperty("afterCount", afterEvidence.get("count").getAsInt());
        containerDelta.addProperty("clickType", clickTypeName);
        containerDelta.addProperty("button", button);
        delta.add("container", containerDelta);
        sendActionResult(command, actionName, "COMPLETED", 0, "", "", delta);
        log("MC_AI_AGENT_CLICK_SLOT tick=" + tickCount + " containerId=" + containerId
                + " slot=" + slot + " button=" + button);
    }

    private static void moveInventorySlots(Object client, Object player, JsonObject command, String actionName,
                                           int from, int to, int button, boolean twoClicks) throws Exception {
        if (gameModeClick == null || containerInputPickup == null) {
            sendActionResult(command, actionName, "REJECTED", 0,
                    "no mapped container click method", "UNSUPPORTED", new JsonObject());
            log("MC_AI_AGENT_MOVE_ITEM_ERROR no mapped container click method");
            return;
        }
        if (from < 0 || to < 0 || from > 255 || to > 255) {
            sendActionResult(command, actionName, "REJECTED", 0,
                    "bad slot from=" + from + " to=" + to, "INVALID_ARGUMENT", new JsonObject());
            log("MC_AI_AGENT_MOVE_ITEM_ERROR bad slot from=" + from + " to=" + to);
            return;
        }
        Object menu = containerMenuField.get(player);
        int containerId = menu != null && containerMenuIdField != null ? containerMenuIdField.getInt(menu) : 0;
        JsonObject beforeFrom = containerSlotEvidence(menu, from);
        JsonObject beforeTo = containerSlotEvidence(menu, to);
        Object gameMode = gameModeField.get(client);
        gameModeClick.invoke(gameMode, containerId, from, button, containerInputPickup, player);
        gameModeClick.invoke(gameMode, containerId, to, button, containerInputPickup, player);
        JsonObject afterFrom = containerSlotEvidence(menu, from);
        JsonObject afterTo = containerSlotEvidence(menu, to);
        JsonObject delta = new JsonObject();
        JsonObject inv = new JsonObject();
        inv.addProperty("fromSlot", from);
        inv.addProperty("toSlot", to);
        inv.addProperty("fromItemIdBefore", beforeFrom.get("itemId").getAsString());
        inv.addProperty("fromItemIdAfter", afterFrom.get("itemId").getAsString());
        inv.addProperty("toItemIdBefore", beforeTo.get("itemId").getAsString());
        inv.addProperty("toItemIdAfter", afterTo.get("itemId").getAsString());
        inv.addProperty("toCountAfter", afterTo.get("count").getAsInt());
        delta.add("inventory", inv);
        sendActionResult(command, actionName, "COMPLETED", 0, "", "", delta);
        log("MC_AI_AGENT_MOVE_ITEM tick=" + tickCount + " containerId=" + containerId
                + " from=" + from + " to=" + to + " button=" + button);
    }

    private static Object directionFor(String name) {
        return switch (name.toLowerCase(Locale.ROOT)) {
            case "down" -> directionDown;
            case "up" -> directionUp;
            case "north" -> directionNorth;
            case "south" -> directionSouth;
            case "west" -> directionWest;
            default -> directionEast;
        };
    }

    /** Screen open: restore the original input and drop queued AI commands (ping still answered). */
    private static void releaseWhileScreenOpen(Object client, Object player) throws Exception {
        if (inputOn) {
            restoreInput(player);
        }
        if (server == null) {
            return;
        }
        for (int i = 0; i < 256; i++) {
            JsonObject command = SYNTHETIC_COMMANDS.poll();
            if (command == null) {
                command = server.pollCommand();
            }
            if (command == null) {
                break;
            }
            String type = command.has("type") ? command.get("type").getAsString() : "";
            if ("ping".equals(type)) {
                JsonObject pong = new JsonObject();
                pong.addProperty("type", "pong");
                if (command.has("id")) {
                    pong.addProperty("id", command.get("id").getAsString());
                }
                server.send(pong);
            } else if ("close_screen".equals(type)) {
                closeScreenAck(client, player, command);
            } else if ("request_container".equals(type)) {
                handleRequestContainer(player, command);
            } else if ("request_inventory".equals(type)) {
                handleRequestInventory(player, command);
            } else if ("request_capabilities".equals(type)) {
                handleCapabilityRequest(command);
            } else if ("operation_request".equals(type)) {
                handleOperationRequest(client, player, command);
            } else if ("click_container_slot".equals(type)) {
                handleClickContainerSlotCommand(client, player, command);
            } else if ("click_menu_button".equals(type)) {
                handleClickMenuButton(client, player, command);
            } else if ("anvil_rename".equals(type)) {
                handleAnvilRename(player, command);
            } else if ("player.respawn".equals(type) || "respawn_player".equals(type)) {
                handleRespawn(player, command);
            } else if ("shield.block".equals(type) || "shield_block".equals(type)) {
                handleShieldBlock(player, command);
            } else if ("game.mode".equals(type) || "set_game_mode".equals(type)) {
                handleGameMode(client, player, command);
            } else if ("trade.select".equals(type) || "trade_select".equals(type)) {
                handleTradeSelect(client, player, command);
            } else if ("beacon.effect".equals(type) || "beacon_effect".equals(type)) {
                handleBeaconEffect(player, command);
            } else if ("elytra.fly".equals(type) || "elytra_fly".equals(type)) {
                handleElytraFly(player, command);
            } else if ("move_item".equals(type) || "inventory_move".equals(type)
                    || "inventory_equip".equals(type)) {
                handleInventoryMoveCommand(client, player, command, type);
            }
        }
    }

    private static Object activeClientPlayer() throws Exception {
        if (activeClient == null || playerField == null) return null;
        return playerField.get(activeClient);
    }

    private static JsonObject stackRef(Object stack) throws Exception {
        JsonObject ref = new JsonObject();
        if (stack == null || (Boolean) stackIsEmpty.invoke(stack)) {
            ref.addProperty("itemId", "");
            ref.addProperty("count", 0);
            return ref;
        }
        Object item = stackGetItem.invoke(stack);
        ref.addProperty("itemId", String.valueOf(registryGetKey.invoke(itemRegistry, item)));
        ref.addProperty("count", ((Number) stackGetCount.invoke(stack)).intValue());
        return ref;
    }

    private static JsonObject offerJson(Object offer, int index) throws Exception {
        JsonObject entry = new JsonObject();
        entry.addProperty("index", index);
        entry.add("itemCostA", stackRef(merchantCostA.invoke(offer)));
        entry.add("itemCostB", stackRef(merchantCostB.invoke(offer)));
        entry.add("result", stackRef(merchantResult.invoke(offer)));
        entry.addProperty("uses", ((Number) merchantUses.invoke(offer)).intValue());
        entry.addProperty("maxUses", ((Number) merchantMaxUses.invoke(offer)).intValue());
        boolean out = (Boolean) merchantOutOfStock.invoke(offer);
        entry.addProperty("tradeable", !out);
        return entry;
    }

    private static int countInventoryItem(Object player, String itemId) {
        try {
            Object inventory = getInventory.invoke(player);
            Object items = inventoryItemsField.get(inventory);
            int total = 0;
            for (Object stack : (Iterable<?>) items) {
                if (stack == null || (Boolean) stackIsEmpty.invoke(stack)) continue;
                Object item = stackGetItem.invoke(stack);
                if (itemId.equals(String.valueOf(registryGetKey.invoke(itemRegistry, item)))) {
                    total += ((Number) stackGetCount.invoke(stack)).intValue();
                }
            }
            return total;
        } catch (Throwable failure) {
            return -1;
        }
    }

    private static JsonObject buildVillagerTrades(Object menu, Object player) throws Exception {
        JsonObject observation = new JsonObject();
        com.google.gson.JsonArray offers = new com.google.gson.JsonArray();
        Object list = merchantGetOffers.invoke(menu);
        int index = 0;
        if (list != null) {
            for (Object offer : (Iterable<?>) list) {
                if (offer == null) continue;
                offers.add(offerJson(offer, index++));
            }
        }
        observation.add("offers", offers);
        observation.addProperty("villagerLevel", ((Number) merchantGetTraderLevel.invoke(menu)).intValue());
        observation.addProperty("xp", ((Number) merchantGetTraderXp.invoke(menu)).intValue());
        int emeralds = player == null ? -1 : countInventoryItem(player, "minecraft:emerald");
        if (emeralds >= 0) observation.addProperty("emeraldBalance", emeralds);
        return observation;
    }

    private static void handleTradeSelect(Object client, Object player, JsonObject command) {
        try {
            if (merchantMenuClass == null || gameModeClickButton == null || containerMenuField == null
                    || containerMenuIdField == null || gameModeClick == null || containerMenuSlotsField == null) {
                sendActionResult(command, "trade.select", "REJECTED", 0,
                        "merchant trading mapping missing", "UNSUPPORTED", new JsonObject());
                return;
            }
            Object menu = containerMenuField.get(player);
            if (menu == null || !merchantMenuClass.isInstance(menu)) {
                sendActionResult(command, "trade.select", "REJECTED", 0,
                        "no villager trading menu", "NOT_APPLICABLE", new JsonObject());
                return;
            }
            int offerIndex = command.has("offerIndex") ? command.get("offerIndex").getAsInt() : -1;
            Object list = merchantGetOffers.invoke(menu);
            java.util.List<Object> offers = new java.util.ArrayList<>();
            if (list != null) for (Object offer : (Iterable<?>) list) offers.add(offer);
            if (offerIndex < 0 || offerIndex >= offers.size()) {
                sendActionResult(command, "trade.select", "REJECTED", 0,
                        "offerIndex out of range: " + offerIndex, "INVALID_ARGUMENT", new JsonObject());
                return;
            }
            if (!pendingTradeRequestId.isEmpty()) {
                sendActionResult(command, "trade.select", "REJECTED", 0,
                        "another trade selection is pending", "INVALID_ARGUMENT", new JsonObject());
                return;
            }
            Object offer = offers.get(offerIndex);
            pendingTradeOfferBefore = offerJson(offer, offerIndex);
            int containerId = containerMenuIdField.getInt(menu);
            gameModeClickButton.invoke(gameModeField.get(client), containerId, offerIndex);
            pendingTradeRequestId = command.has("requestId") ? command.get("requestId").getAsString() : "";
            pendingTradeCommand = command;
            pendingTradeOffer = offerIndex;
            pendingTradeStep = 0;
            pendingTradeStartTick = tickCount;
            if (!pendingTradeRequestId.isEmpty()) {
                JsonObject started = new JsonObject();
                started.addProperty("requestId", pendingTradeRequestId);
                started.addProperty("offerIndex", offerIndex);
                sendActionResult(command, "trade.select", "STARTED", 0, "offer selected", "", started);
            }
            log("MC_AI_AGENT_TRADE_SELECT tick=" + tickCount + " offerIndex=" + offerIndex);
        } catch (Throwable failure) {
            sendActionResult(command, "trade.select", "FAILED", 0,
                    String.valueOf(failure), "INTERNAL_ERROR", new JsonObject());
            log("MC_AI_AGENT_TRADE_SELECT_ERROR " + failure);
        }
    }

    private static void completePendingTrade() {
        if (pendingTradeRequestId.isEmpty()) return;
        long elapsed = tickCount - pendingTradeStartTick;
        if (pendingTradeStep == 0 && elapsed >= 4) {
            try {
                Object player = activeClientPlayer();
                if (player == null) return;
                Object menu = containerMenuField.get(player);
                if (menu == null || merchantMenuClass == null || !merchantMenuClass.isInstance(menu)) {
                    sendActionResult(pendingTradeCommand, "trade.select", "FAILED", 0,
                            "trading menu closed before taking result", "NOT_APPLICABLE", new JsonObject());
                    pendingTradeRequestId = "";
                    return;
                }
                Object clickValue = CONTAINER_INPUTS.get("QUICK_MOVE");
                if (gameModeClick == null || clickValue == null) {
                    sendActionResult(pendingTradeCommand, "trade.select", "FAILED", 0,
                            "QUICK_MOVE container input missing", "UNSUPPORTED", new JsonObject());
                    pendingTradeRequestId = "";
                    return;
                }
                int containerId = containerMenuIdField.getInt(menu);
                gameModeClick.invoke(gameModeField.get(activeClient), containerId, 2, 0, clickValue, player);
                pendingTradeStep = 1;
            } catch (Throwable failure) {
                sendActionResult(pendingTradeCommand, "trade.select", "FAILED", 0,
                        String.valueOf(failure), "INTERNAL_ERROR", new JsonObject());
                pendingTradeRequestId = "";
            }
            return;
        }
        if (pendingTradeStep == 1 && elapsed >= 10) {
            try {
                Object player = activeClientPlayer();
                Object menu = player == null ? null : containerMenuField.get(player);
                JsonObject delta = new JsonObject();
                delta.addProperty("offerIndex", pendingTradeOffer);
                if (menu != null && merchantMenuClass != null && merchantMenuClass.isInstance(menu)) {
                    java.util.List<Object> offers = new java.util.ArrayList<>();
                    Object list = merchantGetOffers.invoke(menu);
                    if (list != null) for (Object offer : (Iterable<?>) list) offers.add(offer);
                    if (pendingTradeOffer >= 0 && pendingTradeOffer < offers.size()) {
                        JsonObject after = offerJson(offers.get(pendingTradeOffer), pendingTradeOffer);
                        delta.add("resultItem", after.get("result"));
                        delta.addProperty("resultCount", after.getAsJsonObject("result").get("count").getAsInt());
                        delta.addProperty("tradesUsed", after.get("uses").getAsInt());
                        delta.addProperty("usesBefore", pendingTradeOfferBefore.get("uses").getAsInt());
                    }
                }
                if (!delta.has("resultItem")) {
                    JsonObject resultRef = new JsonObject();
                    resultRef.addProperty("itemId", "");
                    resultRef.addProperty("count", 0);
                    delta.add("resultItem", resultRef);
                    delta.addProperty("resultCount", 0);
                    delta.addProperty("tradesUsed", 0);
                    delta.addProperty("usesBefore", 0);
                }
                sendActionResult(pendingTradeCommand, "trade.select", "COMPLETED", 0,
                        "trade selected and result quick-moved", "", delta);
                pendingTradeRequestId = "";
                pendingTradeCommand = null;
                pendingTradeOffer = -1;
            } catch (Throwable failure) {
                sendActionResult(pendingTradeCommand, "trade.select", "FAILED", 0,
                        String.valueOf(failure), "INTERNAL_ERROR", new JsonObject());
                pendingTradeRequestId = "";
            }
        } else if (elapsed > 80) {
            sendActionResult(pendingTradeCommand, "trade.select", "FAILED", 0,
                    "trade selection/result timed out", "TIMEOUT", new JsonObject());
            pendingTradeRequestId = "";
        }
    }

    private static void handleElytraFly(Object player, JsonObject command) {
        try {
            if (playerCommandPacketCtor == null || startFallFlyingAction == null
                    || localPlayerConnectionField == null || packetListenerSend == null) {
                sendActionResult(command, "elytra.fly", "REJECTED", 0,
                        "player command packet mapping missing", "UNSUPPORTED", new JsonObject());
                return;
            }
            Object connection = localPlayerConnectionField.get(player);
            if (connection == null) {
                sendActionResult(command, "elytra.fly", "FAILED", 0,
                        "no connection", "INTERNAL_ERROR", new JsonObject());
                return;
            }
            Object packet = playerCommandPacketCtor.newInstance(player, startFallFlyingAction);
            packetListenerSend.invoke(connection, packet);
            sendActionResult(command, "elytra.fly", "COMPLETED", 0,
                    "START_FALL_FLYING packet sent", "", new JsonObject());
            log("MC_AI_AGENT_ELYTRA_FLY_SENT tick=" + tickCount);
        } catch (Throwable failure) {
            sendActionResult(command, "elytra.fly", "FAILED", 0,
                    String.valueOf(failure), "INTERNAL_ERROR", new JsonObject());
            log("MC_AI_AGENT_ELYTRA_FLY_ERROR " + failure);
        }
    }

    private static void handleBeaconEffect(Object player, JsonObject command) {
        try {
            if (beaconPacketCtor == null || beaconSpeedEffect == null || localPlayerConnectionField == null
                    || packetListenerSend == null) {
                sendActionResult(command, "beacon.effect", "REJECTED", 0,
                        "beacon packet mapping missing", "UNSUPPORTED", new JsonObject());
                return;
            }
            String primary = command.has("primary")
                    ? command.get("primary").getAsString().toLowerCase(Locale.ROOT) : "speed";
            if (!"speed".equals(primary)) {
                sendActionResult(command, "beacon.effect", "REJECTED", 0,
                        "only speed primary is mapped in this probe build", "INVALID_ARGUMENT", new JsonObject());
                return;
            }
            Object connection = localPlayerConnectionField.get(player);
            if (connection == null) {
                sendActionResult(command, "beacon.effect", "FAILED", 0,
                        "no connection", "INTERNAL_ERROR", new JsonObject());
                return;
            }
            Object packet = beaconPacketCtor.newInstance(java.util.Optional.of(beaconSpeedEffect),
                    java.util.Optional.empty());
            packetListenerSend.invoke(connection, packet);
            JsonObject delta = new JsonObject();
            delta.addProperty("primary", primary);
            sendActionResult(command, "beacon.effect", "COMPLETED", 0,
                    "beacon effect packet sent", "", delta);
            log("MC_AI_AGENT_BEACON_EFFECT_SENT tick=" + tickCount + " primary=" + primary);
        } catch (Throwable failure) {
            sendActionResult(command, "beacon.effect", "FAILED", 0,
                    String.valueOf(failure), "INTERNAL_ERROR", new JsonObject());
            log("MC_AI_AGENT_BEACON_EFFECT_ERROR " + failure);
        }
    }

    private static void handleRespawn(Object player, JsonObject command) {
        try {
            if (respawnPacketCtor == null || respawnAction == null || localPlayerConnectionField == null
                    || packetListenerSend == null) {
                sendActionResult(command, "player.respawn", "REJECTED", 0,
                        "respawn packet mapping missing", "UNSUPPORTED", new JsonObject());
                return;
            }
            boolean dead = lastScreenName != null && lastScreenName.contains("DeathScreen");
            if (!dead && lastPlayerStateJson.has("health")
                    && lastPlayerStateJson.get("health").getAsFloat() <= 0f) {
                dead = true;
            }
            if (!dead) {
                sendActionResult(command, "player.respawn", "REJECTED", 0,
                        "player is not dead", "INVALID_ARGUMENT", new JsonObject());
                return;
            }
            if (!pendingRespawnRequestId.isEmpty()) {
                sendActionResult(command, "player.respawn", "REJECTED", 0,
                        "respawn already pending", "INVALID_ARGUMENT", new JsonObject());
                return;
            }
            Object connection = localPlayerConnectionField.get(player);
            if (connection == null) {
                sendActionResult(command, "player.respawn", "FAILED", 0,
                        "no connection", "INTERNAL_ERROR", new JsonObject());
                return;
            }
            Object packet = respawnPacketCtor.newInstance(respawnAction);
            packetListenerSend.invoke(connection, packet);
            // Vanilla DeathScreen does player.respawn() AND minecraft.setScreen(null); sending
            // only the packet leaves the death/loading screen in place and the client never
            // becomes controllable again. Clear the screen immediately after the packet.
            if (setScreen != null && activeClient != null) {
                setScreen.invoke(activeClient, (Object) null);
            }
            pendingRespawnRequestId = command.has("requestId") ? command.get("requestId").getAsString() : "";
            pendingRespawnCommand = command;
            respawnStartTick = tickCount;
            respawnPendingLogs = 0;
            log("MC_AI_AGENT_RESPAWN_SENT tick=" + tickCount);
        } catch (Throwable failure) {
            sendActionResult(command, "player.respawn", "FAILED", 0,
                    String.valueOf(failure), "INTERNAL_ERROR", new JsonObject());
            log("MC_AI_AGENT_RESPAWN_ERROR " + failure);
        }
    }

    private static void completePendingRespawn(JsonObject state) {
        if (pendingRespawnRequestId.isEmpty()) return;
        boolean screenGone = !state.has("screen") || state.get("screen").getAsString().isEmpty();
        boolean controllable = state.has("controllable") && state.get("controllable").getAsBoolean();
        float health = state.has("health") ? state.get("health").getAsFloat() : 0f;
        boolean receivingScreen = lastScreenName != null
                && (lastScreenName.contains("ReceivingLevelScreen")
                || (receivingLevelScreenClass != null && lastScreenName.equals(receivingLevelScreenClass.getName())));
        if (respawnPendingLogs++ < 8) {
            log("MC_AI_AGENT_RESPAWN_PENDING tick=" + tickCount + " screen=" + lastScreenName
                    + " health=" + health + " controllable=" + controllable
                    + " receivingScreen=" + receivingScreen);
        }
        if (!screenGone && health > 0f && receivingScreen) {
            // 1.21.1 ReceivingLevelScreen waits for LevelRenderer.hasRenderedAllChunks(); under
            // the headless render-skip that never becomes true, so it only auto-closes after its
            // 30s fallback. During an explicit pending respawn the server already respawned the
            // player (health>0); dismiss this loading overlay so the client becomes controllable.
            try {
                if (setScreen != null && activeClient != null) {
                    setScreen.invoke(activeClient, (Object) null);
                    log("MC_AI_AGENT_RESPAWN_DISMISS_RECEIVING_SCREEN tick=" + tickCount);
                }
            } catch (Throwable failure) {
                log("MC_AI_AGENT_RESPAWN_DISMISS_ERROR " + failure);
            }
            return;
        }
        if (screenGone && controllable && health > 0f) {
            JsonObject delta = new JsonObject();
            delta.addProperty("controllable", true);
            delta.addProperty("deathScreenGone", true);
            if (state.has("x")) delta.addProperty("x", state.get("x").getAsDouble());
            if (state.has("y")) delta.addProperty("y", state.get("y").getAsDouble());
            if (state.has("z")) delta.addProperty("z", state.get("z").getAsDouble());
            if (state.has("health")) delta.addProperty("health", state.get("health").getAsFloat());
            sendActionResult(pendingRespawnCommand, "player.respawn", "COMPLETED", 0,
                    "respawned", "", delta);
            pendingRespawnRequestId = "";
            pendingRespawnCommand = null;
        } else if (tickCount - respawnStartTick > 120) {
            sendActionResult(pendingRespawnCommand, "player.respawn", "FAILED", 0,
                    "respawn screen did not clear", "TIMEOUT", new JsonObject());
            pendingRespawnRequestId = "";
            pendingRespawnCommand = null;
        }
    }

    private static void handleShieldBlock(Object player, JsonObject command) {
        try {
            if (holdUseTicks > 0) {
                sendActionResult(command, "shield.block", "REJECTED", 0,
                        "use already active", "INVALID_ARGUMENT", new JsonObject());
                return;
            }
            Object inventory = getInventory.invoke(player);
            Object items = inventoryItemsField.get(inventory);
            int selected = inventorySelectedField.getInt(inventory);
            Object stack = ((java.util.List<?>) items).get(selected);
            boolean shield = false;
            if (stack != null && !(Boolean) stackIsEmpty.invoke(stack)) {
                Object item = stackGetItem.invoke(stack);
                Object key = registryGetKey.invoke(itemRegistry, item);
                shield = "minecraft:shield".equals(String.valueOf(key));
            }
            if (!shield) {
                sendActionResult(command, "shield.block", "REJECTED", 0,
                        "shield not selected in main hand", "INVALID_ARGUMENT", new JsonObject());
                return;
            }
            int ticks = command.has("ticks") ? command.get("ticks").getAsInt() : 30;
            if (ticks < 1) ticks = 1;
            if (ticks > 200) ticks = 200;
            String handName = command.has("hand") ? command.get("hand").getAsString() : "main";
            holdUseHand = "off".equalsIgnoreCase(handName) ? offHand : mainHand;
            holdUseTicks = ticks;
            holdUseCount = 0;
            holdUseRequestId = command.has("requestId") ? command.get("requestId").getAsString() : "";
            holdUseActionName = "shield.block";
            if (!holdUseRequestId.isEmpty()) {
                JsonObject started = new JsonObject();
                started.addProperty("requestId", holdUseRequestId);
                started.addProperty("hand", handName);
                started.addProperty("ticks", ticks);
                sendActionResult(command, "shield.block", "STARTED", 0, "", "", started);
            }
            log("MC_AI_AGENT_SHIELD_STARTED tick=" + tickCount + " ticks=" + ticks);
        } catch (Throwable failure) {
            sendActionResult(command, "shield.block", "FAILED", 0,
                    String.valueOf(failure), "INTERNAL_ERROR", new JsonObject());
            log("MC_AI_AGENT_SHIELD_ERROR " + failure);
        }
    }

    private static void handleGameMode(Object client, Object player, JsonObject command) {
        try {
            if (packetListenerSendCommand == null || localPlayerConnectionField == null) {
                sendActionResult(command, "game.mode", "REJECTED", 0,
                        "command packet mapping missing", "UNSUPPORTED", new JsonObject());
                return;
            }
            String mode = command.has("mode") ? command.get("mode").getAsString().toLowerCase(Locale.ROOT) : "";
            if (!java.util.Set.of("survival", "creative", "adventure", "spectator").contains(mode)) {
                sendActionResult(command, "game.mode", "REJECTED", 0,
                        "invalid mode: " + mode, "INVALID_ARGUMENT", new JsonObject());
                return;
            }
            if (localHasPermissions != null) {
                Boolean permitted = (Boolean) localHasPermissions.invoke(player, 2);
                if (permitted == null || !permitted) {
                    sendActionResult(command, "game.mode", "REJECTED", 0,
                            "operator permission required", "INSUFFICIENT_PERMISSION", new JsonObject());
                    return;
                }
            }
            Object connection = localPlayerConnectionField.get(player);
            if (connection == null) {
                sendActionResult(command, "game.mode", "FAILED", 0,
                        "no connection", "INTERNAL_ERROR", new JsonObject());
                return;
            }
            String wireCommand = "gamemode " + mode;
            packetListenerSendCommand.invoke(connection, wireCommand);
            JsonObject delta = new JsonObject();
            delta.addProperty("mode", mode);
            delta.addProperty("command", wireCommand);
            sendActionResult(command, "game.mode", "COMPLETED", 0,
                    "game mode command sent", "", delta);
            log("MC_AI_AGENT_GAMEMODE_SENT tick=" + tickCount + " mode=" + mode);
        } catch (Throwable failure) {
            sendActionResult(command, "game.mode", "FAILED", 0,
                    String.valueOf(failure), "INTERNAL_ERROR", new JsonObject());
            log("MC_AI_AGENT_GAMEMODE_ERROR " + failure);
        }
    }

    private static void handleClickMenuButton(Object client, Object player, JsonObject command) {
        try {
            if (gameModeClickButton == null || containerMenuField == null || containerMenuIdField == null) {
                sendActionResult(command, "click_menu_button", "REJECTED", 0,
                        "menu button click not mapped", "UNSUPPORTED", new JsonObject());
                return;
            }
            Object menu = containerMenuField.get(player);
            int containerId = containerMenuIdField.getInt(menu);
            int buttonId = command.has("buttonId") ? command.get("buttonId").getAsInt() : -1;
            if (buttonId < 0) {
                sendActionResult(command, "click_menu_button", "REJECTED", 0,
                        "buttonId required", "INVALID_ARGUMENT", new JsonObject());
                return;
            }
            gameModeClickButton.invoke(gameModeField.get(client), containerId, buttonId);
            log("MC_AI_AGENT_MENU_BUTTON tick=" + tickCount + " containerId=" + containerId + " button=" + buttonId);
            JsonObject delta = new JsonObject();
            delta.addProperty("containerId", containerId);
            delta.addProperty("buttonId", buttonId);
            sendActionResult(command, "click_menu_button", "COMPLETED", 0,
                    "menu button clicked", "", delta);
        } catch (Throwable failure) {
            sendActionResult(command, "click_menu_button", "FAILED", 0,
                    String.valueOf(failure), "INTERNAL_ERROR", new JsonObject());
            log("MC_AI_AGENT_MENU_BUTTON_ERROR " + failure);
        }
    }

    private static void handleAnvilRename(Object player, JsonObject command) {
        try {
            if (anvilMenuClass == null || anvilSetItemName == null || containerMenuField == null) {
                sendActionResult(command, "anvil_rename", "REJECTED", 0,
                        "anvil rename not mapped", "UNSUPPORTED", new JsonObject());
                return;
            }
            Object menu = containerMenuField.get(player);
            if (menu == null || !anvilMenuClass.isInstance(menu)) {
                sendActionResult(command, "anvil_rename", "REJECTED", 0,
                        "current menu is not anvil", "NOT_APPLICABLE", new JsonObject());
                return;
            }
            String text = command.has("text") ? command.get("text").getAsString() : "";
            anvilSetItemName.invoke(menu, text);
            if (renameItemPacketCtor != null && localPlayerConnectionField != null && packetListenerSend != null) {
                Object connection = localPlayerConnectionField.get(player);
                if (connection != null) {
                    Object packet = renameItemPacketCtor.newInstance(text);
                    packetListenerSend.invoke(connection, packet);
                }
            }
            JsonObject delta = new JsonObject();
            delta.addProperty("text", text);
            sendActionResult(command, "anvil_rename", "COMPLETED", 0,
                    "anvil rename applied and packet sent", "", delta);
        } catch (Throwable failure) {
            sendActionResult(command, "anvil_rename", "FAILED", 0,
                    String.valueOf(failure), "INTERNAL_ERROR", new JsonObject());
            log("MC_AI_AGENT_ANVIL_ERROR " + failure);
        }
    }

    private static String enchantmentIdForId(int id) {
        if (id < 0 || activeClient == null || levelRegistryAccess == null
                || registryAccessRegistryOrThrow == null || idMapById == null
                || enchantmentResourceKey == null || registryGetKey == null) {
            return "";
        }
        try {
            Object level = levelField.get(activeClient);
            if (level == null) return "";
            Object access = levelRegistryAccess.invoke(level);
            Object registry = registryAccessRegistryOrThrow.invoke(access, enchantmentResourceKey);
            Object enchantment = idMapById.invoke(registry, id);
            if (enchantment == null) return "";
            return String.valueOf(registryGetKey.invoke(registry, enchantment));
        } catch (Throwable failure) {
            return "";
        }
    }

    private static void appendEnchantOptions(JsonObject snapshot, Object menu) {
        if (menu == null || enchantmentMenuClass == null || !enchantmentMenuClass.isInstance(menu)
                || enchantCostsField == null) {
            return;
        }
        try {
            int[] costs = (int[]) enchantCostsField.get(menu);
            int[] clues = enchantClueField == null ? null : (int[]) enchantClueField.get(menu);
            int[] levels = enchantLevelClueField == null ? null : (int[]) enchantLevelClueField.get(menu);
            if (costs == null) return;
            JsonArray options = new JsonArray();
            for (int i = 0; i < costs.length; i++) {
                if (costs[i] <= 0 && (clues == null || clues[i] < 0)) continue;
                JsonObject option = new JsonObject();
                option.addProperty("slot", i);
                option.addProperty("levelCost", Math.max(0, costs[i]));
                option.addProperty("enchantmentId", clues == null ? "" : enchantmentIdForId(clues[i]));
                option.addProperty("level", levels == null ? 0 : Math.max(0, levels[i]));
                options.add(option);
            }
            if (options.size() > 0) snapshot.add("enchantOptions", options);
        } catch (Throwable failure) {
            // optional additive field
        }
    }

    private static void handleRequestInventory(Object player, JsonObject command) throws Exception {
        Object inventory = getInventory.invoke(player);
        Object items = inventoryItemsField.get(inventory);
        int selected = inventorySelectedField.getInt(inventory);
        JsonArray slots = new JsonArray();
        int index = 0;
        for (Object stack : (Iterable<?>) items) {
            if (stack != null && !(Boolean) stackIsEmpty.invoke(stack)) {
                Object item = stackGetItem.invoke(stack);
                Object key = registryGetKey.invoke(itemRegistry, item);
                JsonObject entry = new JsonObject();
                entry.addProperty("slot", index);
                entry.addProperty("itemId", String.valueOf(key));
                entry.addProperty("count", ((Number) stackGetCount.invoke(stack)).intValue());
                addSlotComponents(entry, stack);
                slots.add(entry);
            }
            index++;
        }
        JsonObject snapshot = new JsonObject();
        snapshot.addProperty("type", "inventory_snapshot");
        snapshot.addProperty("requestId", command.has("requestId") ? command.get("requestId").getAsString() : "");
        snapshot.addProperty("selectedSlot", selected);
        snapshot.add("slots", slots);
        server.send(snapshot);
    }

    private static void handleClickContainerSlotCommand(Object client, Object player, JsonObject command) {
        try {
            int slot = command.has("slot") ? command.get("slot").getAsInt() : -1;
            int button = command.has("button") ? command.get("button").getAsInt() : 0;
            String clickType = (command.has("clickType") ? command.get("clickType").getAsString() : "PICKUP")
                    .toUpperCase(Locale.ROOT);
            Object clickValue = CONTAINER_INPUTS.get(clickType);
            if (clickValue == null) {
                sendActionResult(command, "click_container_slot", "REJECTED", 0,
                        "unsupported clickType: " + clickType, "UNSUPPORTED", new JsonObject());
                return;
            }
            boolean buttonOk = switch (clickType) {
                case "SWAP" -> button >= 0 && button <= 8;
                case "THROW" -> button >= 0 && button <= 1;
                case "PICKUP", "QUICK_MOVE", "CLONE", "QUICK_CRAFT", "PICKUP_ALL" -> button >= 0 && button <= 2;
                default -> false;
            };
            if (!buttonOk) {
                sendActionResult(command, "click_container_slot", "REJECTED", 0,
                        "bad button " + button + " for " + clickType, "INVALID_ARGUMENT", new JsonObject());
                return;
            }
            clickContainerSlot(client, player, command, "click_container_slot", slot, button, clickValue, clickType);
        } catch (Throwable failure) {
            sendActionResult(command, "click_container_slot", "FAILED", 0,
                    String.valueOf(failure), "INTERNAL_ERROR", new JsonObject());
            log("MC_AI_AGENT_CLICK_SLOT_ERROR " + failure);
        }
    }

    private static void handleInventoryMoveCommand(Object client, Object player, JsonObject command,
                                                   String actionName) {
        try {
            int from;
            int to;
            if ("inventory_equip".equals(actionName)) {
                from = command.has("slot") ? command.get("slot").getAsInt() : -1;
                to = command.has("armorSlot") ? command.get("armorSlot").getAsInt() : -1;
            } else {
                from = command.has("fromSlot") ? command.get("fromSlot").getAsInt() : -1;
                to = command.has("toSlot") ? command.get("toSlot").getAsInt() : -1;
            }
            int button = command.has("button") ? command.get("button").getAsInt() : 0;
            moveInventorySlots(client, player, command, actionName, from, to, button, true);
        } catch (Throwable failure) {
            sendActionResult(command, actionName, "FAILED", 0,
                    String.valueOf(failure), "INTERNAL_ERROR", new JsonObject());
            log("MC_AI_AGENT_MOVE_ITEM_ERROR " + failure);
        }
    }

    private static void closeScreen(Object client, Object player) throws Exception {
        closeContainer.invoke(player);
        setScreen.invoke(client, (Object) null);
    }

    private static void closeScreenAck(Object client, Object player, JsonObject command) throws Exception {
        closeScreen(client, player);
        if (command != null && command.has("requestId")) {
            sendActionResult(command, "close_screen", "COMPLETED", 0, "", "", new JsonObject());
        }
    }

    private static String screenName(Object screen) {
        if (containerScreenClass != null && containerScreenClass.isInstance(screen)) {
            return "ContainerScreen";
        }
        return screen.getClass().getName();
    }

    private static void handleRequestContainer(Object player, JsonObject command) throws Exception {
        Object menu = containerMenuField.get(player);
        boolean open = activeClient != null && screenOf(activeClient) != null;
        JsonArray slots = new JsonArray();
        int size = 0;
        if (open && menu != null) {
            Object slotList = containerMenuSlotsField.get(menu);
            int index = 0;
            for (Object slot : (Iterable<?>) slotList) {
                if (slot != null) {
                    Object stack = slotGetItem.invoke(slot);
                    if (stack != null && !(Boolean) stackIsEmpty.invoke(stack)) {
                        Object item = stackGetItem.invoke(stack);
                        Object key = registryGetKey.invoke(itemRegistry, item);
                        JsonObject entry = new JsonObject();
                        entry.addProperty("slot", index);
                        entry.addProperty("itemId", String.valueOf(key));
                        entry.addProperty("count", ((Number) stackGetCount.invoke(stack)).intValue());
                        addSlotComponents(entry, stack);
                        slots.add(entry);
                    }
                }
                index++;
            }
            size = index;
        }
        JsonObject snapshot = new JsonObject();
        snapshot.addProperty("type", "container_snapshot");
        snapshot.addProperty("requestId", command.has("requestId") ? command.get("requestId").getAsString() : "");
        if (command.has("x")) snapshot.addProperty("x", command.get("x").getAsInt());
        if (command.has("y")) snapshot.addProperty("y", command.get("y").getAsInt());
        if (command.has("z")) snapshot.addProperty("z", command.get("z").getAsInt());
        snapshot.addProperty("size", size);
        snapshot.addProperty("open", open);
        if (open && menu != null && containerMenuIdField != null) {
            snapshot.addProperty("containerId", containerMenuIdField.getInt(menu));
        }
        if (open) appendEnchantOptions(snapshot, menu);
        snapshot.add("slots", slots);
        server.send(snapshot);
    }

    private static void processCommands(Object client, Object player) throws Exception {
        if (server == null) {
            return;
        }
        for (int i = 0; i < 256; i++) {
            JsonObject command = SYNTHETIC_COMMANDS.poll();
            if (command == null) {
                command = server.pollCommand();
            }
            if (command == null) {
                break;
            }
            String type = command.has("type") ? command.get("type").getAsString() : "";
            switch (type) {
                case "set_input" -> installInput(player,
                        (float) command.get("forward").getAsDouble(),
                        (float) command.get("sideways").getAsDouble(),
                        command.has("jump") && command.get("jump").getAsBoolean(),
                        command.has("sneak") && command.get("sneak").getAsBoolean(),
                        command.has("sprint") && command.get("sprint").getAsBoolean());
                case "release_input" -> restoreInput(player);
                case "set_look" -> {
                    setYRot.invoke(player, (float) command.get("yaw").getAsDouble());
                    setXRot.invoke(player, (float) command.get("pitch").getAsDouble());
                }
                case "request_blocks" -> {
                    Object level = levelField.get(client);
                    if (level == null) {
                        JsonObject error = new JsonObject();
                        error.addProperty("type", "blocks_error");
                        error.addProperty("requestId", command.has("requestId") ? command.get("requestId").getAsString() : "");
                        error.addProperty("message", "world not joined");
                        server.send(error);
                    } else {
                        JsonObject worldInfo = new JsonObject();
                        worldInfo.addProperty("worldToken", worldToken);
                        worldInfo.addProperty("dimension", dimension);
                        worldInfo.addProperty("minY", minY);
                        worldInfo.addProperty("maxY", maxY);
                        worldInfo.addProperty("tick", tickCount);
                        log("MC_AI_AGENT_BLOCKS_REQUEST tick=" + tickCount);
                        blockSampler.handle(level, command, server, client.getClass().getClassLoader(), worldInfo);
                    }
                }
                case "request_entities" -> {
                    Object level = levelField.get(client);
                    if (level == null) {
                        JsonObject error = new JsonObject();
                        error.addProperty("type", "entities_error");
                        error.addProperty("requestId", command.has("requestId") ? command.get("requestId").getAsString() : "");
                        error.addProperty("message", "world not joined");
                        server.send(error);
                    } else {
                        JsonObject worldInfo = new JsonObject();
                        worldInfo.addProperty("worldToken", worldToken);
                        worldInfo.addProperty("dimension", dimension);
                        worldInfo.addProperty("tick", tickCount);
                        entitySampler.handle(level, player, command, server, client.getClass().getClassLoader(),
                                worldInfo, tickCount);
                    }
                }
                case "action_use" -> {
                    try {
                    String handName = command.has("hand") ? command.get("hand").getAsString() : "main";
                    Object hand = "off".equalsIgnoreCase(handName) ? offHand : mainHand;
                    Object gameMode = gameModeField.get(client);
                    if (command.has("x") && command.has("y") && command.has("z")) {
                        int bx = command.get("x").getAsInt();
                        int by = command.get("y").getAsInt();
                        int bz = command.get("z").getAsInt();
                        Object face = directionFor(command.has("face") ? command.get("face").getAsString() : "up");
                        double u = command.has("u") ? command.get("u").getAsDouble() : 0.5;
                        double v = command.has("v") ? command.get("v").getAsDouble() : 0.5;
                        double hx, hy, hz;
                        if (face == directionUp || face == directionDown) {
                            hx = bx + u; hy = by + (face == directionUp ? 1.0 : 0.0); hz = bz + v;
                        } else if (face == directionNorth || face == directionSouth) {
                            hx = bx + u; hy = by + v; hz = bz + (face == directionSouth ? 1.0 : 0.0);
                        } else {
                            hx = bx + (face == directionEast ? 1.0 : 0.0); hy = by + u; hz = bz + v;
                        }
                        Object pos = blockPosCtor.newInstance(bx, by, bz);
                        Object hitVec = vec3Ctor.newInstance(hx, hy, hz);
                        Object hit = blockHitResultCtor.newInstance(hitVec, face, pos, false);
                        String precheck = "worldBorder=? featureEnabled=?";
                        try {
                            Object level = levelField.get(client);
                            boolean inBorder = true;
                            if (levelGetWorldBorder != null && worldBorderIsWithinBounds != null) {
                                Object wb = levelGetWorldBorder.invoke(level);
                                inBorder = (Boolean) worldBorderIsWithinBounds.invoke(wb, pos);
                            }
                            boolean featureEnabled = true;
                            if (blockRequiredFeatures != null && packetListenerIsFeatureEnabled != null
                                    && level != null && blockStateGetBlock != null) {
                                Object clickedState = getBlockState.invoke(level, pos);
                                Object block = blockStateGetBlock.invoke(clickedState);
                                Object flags = blockRequiredFeatures.invoke(block);
                                Object conn = localPlayerConnectionField.get(player);
                                featureEnabled = (Boolean) packetListenerIsFeatureEnabled.invoke(conn, flags);
                            }
                            precheck = "worldBorder=" + inBorder + " featureEnabled=" + featureEnabled;
                        } catch (Throwable failure) {
                            precheck = "precheckError=" + failure;
                        }
                        log("MC_AI_AGENT_USE_PRECHECK tick=" + tickCount + " " + precheck);
                        try {
                            Object levelD = levelField.get(client);
                            String targetIdD = blockId(getBlockState.invoke(levelD, pos));
                            String pre = "target=" + bx + "," + by + "," + (face == directionUp ? bz : bz + 1) + " targetId=" + targetIdD;
                            try {
                                String px = "?";
                                if (entityGetX != null && entityGetY != null && entityGetZ != null) {
                                    px = entityGetX.invoke(player) + "," + entityGetY.invoke(player) + "," + entityGetZ.invoke(player);
                                }
                                pre += " player=" + px;
                            } catch (Throwable t) { pre += " playerError=" + t; }
                            Object inventoryD = getInventory.invoke(player);
                            Object itemsD = inventoryItemsField.get(inventoryD);
                            int idxD = inventorySelectedField.getInt(inventoryD);
                            Object stackD = ((java.util.List<?>) itemsD).get(idxD);
                            if (stackD != null && !(Boolean) stackIsEmpty.invoke(stackD)
                                    && blockItemClass != null && blockPlaceContextCtor != null) {
                                Object itemD = stackGetItem.invoke(stackD);
                                pre += " item=" + registryGetKey.invoke(itemRegistry, itemD);
                                if (blockItemClass.isInstance(itemD)) {
                                    Object pctxD = blockPlaceContextCtor.newInstance(player, hand, stackD, hit);
                                    boolean canPlaceD = (Boolean) blockPlaceContextCanPlace.invoke(pctxD);
                                    Object updatedD = blockItemUpdatePlacementContext.invoke(itemD, pctxD);
                                    boolean updCanD = updatedD != null && (Boolean) blockPlaceContextCanPlace.invoke(updatedD);
                                    Object placementD = updatedD == null ? null
                                            : blockItemGetPlacementState.invoke(itemD, updatedD);
                                    pre += " canPlace=" + canPlaceD + " updatedCanPlace=" + updCanD
                                            + " placement=" + (placementD == null ? "null" : blockId(placementD));
                                }
                            }
                            StringBuilder near = new StringBuilder();
                            if (levelEntitiesForRendering != null && entityGetX != null && entityGetY != null && entityGetZ != null) {
                                try {
                                    Object iterable = levelEntitiesForRendering.invoke(levelD);
                                    int listed = 0;
                                    for (Object ent : (Iterable<?>) iterable) {
                                        double ex = ((Number) entityGetX.invoke(ent)).doubleValue();
                                        double ey = ((Number) entityGetY.invoke(ent)).doubleValue();
                                        double ez = ((Number) entityGetZ.invoke(ent)).doubleValue();
                                        int txD = bx, tyD = by, tzD = bz;
                                        if (face == directionUp) tyD++;
                                        else if (face == directionDown) tyD--;
                                        else if (face == directionNorth) tzD--;
                                        else if (face == directionSouth) tzD++;
                                        else if (face == directionWest) txD--;
                                        else if (face == directionEast) txD++;
                                        if (ex >= txD - 2 && ex <= txD + 3 && ey >= tyD - 2 && ey <= tyD + 3
                                                && ez >= tzD - 2 && ez <= tzD + 3) {
                                            near.append(ent.getClass().getSimpleName()).append("@")
                                                .append(String.format(java.util.Locale.ROOT, "%.2f,%.2f,%.2f", ex, ey, ez)).append(";");
                                            listed++;
                                            if (listed >= 12) break;
                                        }
                                    }
                                } catch (Throwable t) { near.append("error=").append(t); }
                            }
                            log("MC_AI_AGENT_PLACE_DIAG_BEFORE tick=" + tickCount + " " + pre + " nearby=[" + near + "]");
                        } catch (Throwable failure) {
                            log("MC_AI_AGENT_PLACE_DIAG_BEFORE_ERROR tick=" + tickCount + " " + failure);
                        }
                        Object result = gameModeUseItemOn.invoke(gameMode, player, hand, hit);
                        String clickedId = "";
                        try {
                            Object level = levelField.get(client);
                            if (level != null) {
                                clickedId = blockId(getBlockState.invoke(level, pos));
                            }
                        } catch (Throwable ignored) {
                            clickedId = "?";
                        }
                        String detail = "";
                        try {
                            Object level = levelField.get(client);
                            int tx = bx, ty = by, tz = bz;
                            if (face == directionUp) ty++;
                            else if (face == directionDown) ty--;
                            else if (face == directionNorth) tz--;
                            else if (face == directionSouth) tz++;
                            else if (face == directionWest) tx--;
                            else if (face == directionEast) tx++;
                            Object tpos = blockPosCtor.newInstance(tx, ty, tz);
                            String targetId = blockId(getBlockState.invoke(level, tpos));
                            boolean border = true;
                            if (levelGetWorldBorder != null && worldBorderIsWithinBounds != null) {
                                border = (Boolean) worldBorderIsWithinBounds.invoke(
                                        levelGetWorldBorder.invoke(level), tpos);
                            }
                            boolean bounds = true;
                            if (levelIsInValidBounds != null) {
                                bounds = (Boolean) levelIsInValidBounds.invoke(level, tpos);
                            }
                            String selectedItem = "?";
                            try {
                                Object inventory = getInventory.invoke(player);
                                Object items = inventoryItemsField.get(inventory);
                                int idx = inventorySelectedField.getInt(inventory);
                                Object stack = ((java.util.List<?>) items).get(idx);
                                if (stack != null && !(Boolean) stackIsEmpty.invoke(stack)) {
                                    Object item = stackGetItem.invoke(stack);
                                    selectedItem = String.valueOf(registryGetKey.invoke(itemRegistry, item))
                                            + "x" + stackGetCount.invoke(stack);
                                    if (blockItemClass != null && blockItemClass.isInstance(item)
                                            && blockPlaceContextCtor != null) {
                                        Object pctx = blockPlaceContextCtor.newInstance(player, hand, stack, hit);
                                        boolean canPlace = (Boolean) blockPlaceContextCanPlace.invoke(pctx);
                                        Object ctxPos = blockPlaceContextGetClickedPos.invoke(pctx);
                                        Object updated = blockItemUpdatePlacementContext.invoke(item, pctx);
                                        Object placement = updated == null ? null
                                                : blockItemGetPlacementState.invoke(item, updated);
                                        boolean blockEnabled = true;
                                        if (featureElementIsEnabled != null && levelEnabledFeatures != null) {
                                            Object block = blockStateGetBlock.invoke(
                                                    getBlockState.invoke(level, pos));
                                            blockEnabled = (Boolean) featureElementIsEnabled.invoke(block,
                                                    levelEnabledFeatures.invoke(level));
                                        }
                                        log("MC_AI_AGENT_PLACE_DIAG tick=" + tickCount
                                                + " item=" + item.getClass().getSimpleName()
                                                + " canPlace=" + canPlace + " ctxPos=" + ctxPos
                                                + " updateNull=" + (updated == null)
                                                + " placement=" + (placement == null ? "null"
                                                : blockId(placement))
                                                + " enabled=" + blockEnabled);
                                    }
                                } else {
                                    selectedItem = "";
                                }
                            } catch (Throwable failure) {
                                log("MC_AI_AGENT_PLACE_DIAG_ERROR tick=" + tickCount + " error=" + failure);
                            }
                            log("MC_AI_AGENT_PLACE_DIAG_FLAGS tick=" + tickCount
                                    + " blockItemClass=" + (blockItemClass != null)
                                    + " ctor=" + (blockPlaceContextCtor != null)
                                    + " canPlaceMethod=" + (blockPlaceContextCanPlace != null)
                                    + " gps=" + (blockItemGetPlacementState != null));
                            boolean targetChunkLoaded = true;
                            try {
                                if (getChunkSource != null && getChunk != null && chunkStatusFull != null) {
                                    Object cache = getChunkSource.invoke(level);
                                    Object chunk = getChunk.invoke(cache, tx >> 4, tz >> 4, chunkStatusFull, false);
                                    targetChunkLoaded = chunk != null;
                                }
                            } catch (Throwable ignored) {
                            }
                            detail = " target=" + tx + "," + ty + "," + tz + " targetId=" + targetId
                                    + " border=" + border + " bounds=" + bounds
                                    + " chunkLoaded=" + targetChunkLoaded
                                    + " selected=" + selectedItem;
                        } catch (Throwable failure) {
                            detail = " detailError=" + failure;
                        }
                        log("MC_AI_AGENT_USE_BLOCK tick=" + tickCount + " clicked=" + bx + "," + by + "," + bz
                                + " clickedId=" + clickedId + " face=" + face + " result=" + result + detail);
                        sendActionResult(command, "action_use", "COMPLETED", 0,
                                "useItemOn result=" + result, "", new JsonObject());
                    } else {
                        String ray = "unavailable";
                        try {
                            if (itemGetPlayerPovHitResult != null && clipFluidAny != null) {
                                Object level = levelField.get(client);
                                Object hit = itemGetPlayerPovHitResult.invoke(null, level, player, clipFluidAny);
                                ray = String.valueOf(hit);
                            }
                        } catch (Throwable failure) {
                            ray = "error=" + failure;
                        }
                        Object result = gameModeUseItem.invoke(gameMode, player, hand);
                        log("MC_AI_AGENT_USE_ITEM_NO_COORD result=" + result + " tick=" + tickCount
                                + " gameMode=" + (lastPlayerStateJson.has("gameMode")
                                ? lastPlayerStateJson.get("gameMode").getAsString() : "?")
                                + " pos=" + (lastPlayerStateJson.has("x") ? lastPlayerStateJson.get("x") : "?")
                                + "," + (lastPlayerStateJson.has("y") ? lastPlayerStateJson.get("y") : "?")
                                + "," + (lastPlayerStateJson.has("z") ? lastPlayerStateJson.get("z") : "?")
                                + " ray=" + ray);
                        sendActionResult(command, "action_use", "COMPLETED", 0,
                                "useItem result=" + result + " ray=" + ray, "", new JsonObject());
                    }
                    } catch (Throwable failure) {
                        sendActionResult(command, "action_use", "FAILED", 0,
                                String.valueOf(failure), "INTERNAL_ERROR", new JsonObject());
                        log("MC_AI_AGENT_USE_ERROR " + failure);
                    }
                }
                case "action_attack" -> {
                    Object gameMode = gameModeField.get(client);
                    Object level = levelField.get(client);
                    Object entity = null;
                    if (level != null && command.has("entityId")) {
                        entity = levelGetEntity.invoke(level, command.get("entityId").getAsInt());
                    }
                    if (entity != null) {
                        gameModeAttack.invoke(gameMode, player, entity);
                        JsonObject delta = new JsonObject();
                        delta.addProperty("entityId", command.get("entityId").getAsInt());
                        sendActionResult(command, "action_attack", "COMPLETED", 0, "attack invoked", "", delta);
                    } else {
                        sendActionResult(command, "action_attack", "REJECTED", 0,
                                "entity not found", "NOT_FOUND", new JsonObject());
                    }
                }
                case "action_break" -> {
                    try {
                        if (!command.has("x") || !command.has("y") || !command.has("z")) {
                            sendActionResult(command, "action_break", "REJECTED", 0,
                                    "missing x/y/z", "INVALID_ARGUMENT", new JsonObject());
                            log("MC_AI_AGENT_BREAK_ERROR missing xyz");
                            break;
                        }
                        if (breaking) {
                            JsonObject busyDelta = new JsonObject();
                            busyDelta.addProperty("activeRequestId",
                                    activeBreakRequestId == null ? "" : activeBreakRequestId);
                            sendActionResult(command, "action_break", "REJECTED", 0,
                                    "another block break is already in progress", "BUSY", busyDelta);
                            log("MC_AI_AGENT_BREAK_REJECTED reason=busy active=" + activeBreakRequestId);
                            break;
                        }
                        Object pos = blockPosCtor.newInstance(command.get("x").getAsInt(),
                                command.get("y").getAsInt(), command.get("z").getAsInt());
                        Object face = directionFor(command.has("face") ? command.get("face").getAsString() : "up");
                        Object level = levelField.get(client);
                        if (level == null) {
                            sendActionResult(command, "action_break", "REJECTED", 0,
                                    "world not joined", "WORLD_NOT_JOINED", new JsonObject());
                            log("MC_AI_AGENT_BREAK_ERROR world not joined");
                            break;
                        }
                        boolean air = (Boolean) blockStateIsAir.invoke(getBlockState.invoke(level, pos));
                        if (air) {
                            JsonObject airDelta = new JsonObject();
                            airDelta.addProperty("pos", command.get("x").getAsInt() + "," + command.get("y").getAsInt() + "," + command.get("z").getAsInt());
                            airDelta.addProperty("afterBlockId", "minecraft:air");
                            sendActionResult(command, "action_break", "REJECTED", 0,
                                    "target is air", "TARGET_AIR", airDelta);
                            log("MC_AI_AGENT_BREAK_SKIP tick=" + tickCount + " reason=air pos="
                                    + command.get("x").getAsInt() + "," + command.get("y").getAsInt() + ","
                                    + command.get("z").getAsInt());
                            break;
                        }
                        Object gameMode = gameModeField.get(client);
                        Object stateBefore = getBlockState.invoke(level, pos);
                        breakBeforeBlockId = stateBefore == null ? "" : blockId(stateBefore);
                        boolean started = (Boolean) gameModeStartDestroy.invoke(gameMode, pos, face);
                        breaking = true;
                        breakPos = pos;
                        breakFace = face;
                        breakTicks = 0;
                        breakStartTick = (int) tickCount;
                        activeBreakRequestId = command.has("requestId") ? command.get("requestId").getAsString() : "";
                        activeBreakAction = "action_break";
                        JsonObject startedDelta = new JsonObject();
                        startedDelta.addProperty("pos", command.get("x").getAsInt() + "," + command.get("y").getAsInt() + "," + command.get("z").getAsInt());
                        sendActionResult(command, "action_break", "STARTED", 0, "", "", startedDelta);
                        log("MC_AI_AGENT_BREAK_STARTED tick=" + tickCount + " pos="
                                + command.get("x").getAsInt() + "," + command.get("y").getAsInt() + ","
                                + command.get("z").getAsInt() + " face="
                                + (command.has("face") ? command.get("face").getAsString() : "up")
                                + " started=" + started);
                    } catch (Throwable failure) {
                        boolean hadActive = activeBreakRequestId != null && !activeBreakRequestId.isEmpty();
                        String failedId = activeBreakRequestId;
                        String failedAction = activeBreakAction == null || activeBreakAction.isEmpty()
                                ? "action_break" : activeBreakAction;
                        breaking = false;
                        breakPos = null;
                        breakFace = null;
                        activeBreakRequestId = null;
                        activeBreakAction = "";
                        if (hadActive && (command.get("requestId") == null
                                || !failedId.equals(command.get("requestId").getAsString()))) {
                            JsonObject oldCmd = new JsonObject();
                            oldCmd.addProperty("requestId", failedId);
                            sendActionResult(oldCmd, failedAction, "FAILED", 0,
                                    String.valueOf(failure), "INTERNAL_ERROR", new JsonObject());
                        }
                        sendActionResult(command, "action_break", "FAILED", 0,
                                String.valueOf(failure), "INTERNAL_ERROR", new JsonObject());
                        log("MC_AI_AGENT_BREAK_ERROR " + failure);
                    }
                }
                case "select_slot" -> {
                    try {
                        int slot = command.has("slot") ? command.get("slot").getAsInt() : -1;
                        if (slot < 0 || slot > 8) {
                            sendActionResult(command, "select_slot", "REJECTED", 0,
                                    "slot out of range 0..8", "INVALID_ARGUMENT", new JsonObject());
                            log("MC_AI_AGENT_SELECT_SLOT_ERROR slot=" + slot + " expected=0..8");
                            break;
                        }
                        Object inventory = getInventory.invoke(player);
                        inventorySelectedField.setInt(inventory, slot);
                        syncCarriedSlot(client);
                        JsonObject delta = new JsonObject();
                        delta.addProperty("selectedSlot", inventorySelectedField.getInt(inventory));
                        sendActionResult(command, "select_slot", "COMPLETED", 0, "", "", delta);
                        log("MC_AI_AGENT_SELECT_SLOT tick=" + tickCount + " slot=" + slot);
                    } catch (Throwable failure) {
                        sendActionResult(command, "select_slot", "FAILED", 0,
                                String.valueOf(failure), "INTERNAL_ERROR", new JsonObject());
                        log("MC_AI_AGENT_SELECT_SLOT_ERROR " + failure);
                    }
                }
                case "action_drop" -> {
                    try {
                        boolean fullStack = (command.has("fullStack") && command.get("fullStack").getAsBoolean())
                                || (command.has("all") && command.get("all").getAsBoolean());
                        int dropSlot = -1;
                        if (command.has("slot")) {
                            dropSlot = command.get("slot").getAsInt();
                            if (dropSlot < 0 || dropSlot > 8) {
                                sendActionResult(command, "action_drop", "REJECTED", 0,
                                        "slot out of hotbar range 0..8", "INVALID_ARGUMENT", new JsonObject());
                                break;
                            }
                            Object inv = getInventory.invoke(player);
                            inventorySelectedField.setInt(inv, dropSlot);
                            syncCarriedSlot(client);
                        } else {
                            Object inv = getInventory.invoke(player);
                            dropSlot = inventorySelectedField.getInt(inv);
                        }
                        if (playerDrop != null) {
                            boolean dropped = (Boolean) playerDrop.invoke(player, fullStack);
                            JsonObject delta = new JsonObject();
                            JsonObject invDelta = new JsonObject();
                            invDelta.addProperty("slot", dropSlot);
                            invDelta.addProperty("delta", fullStack ? -1 : -1);
                            delta.add("inventory", invDelta);
                            sendActionResult(command, "action_drop", dropped ? "COMPLETED" : "FAILED",
                                    0, dropped ? "" : "drop returned false", dropped ? "" : "DROP_FAILED", delta);
                            log("MC_AI_AGENT_DROP tick=" + tickCount + " fullStack=" + fullStack + " dropped=" + dropped);
                        } else if (gameModeDropItem != null) {
                            gameModeDropItem.invoke(gameModeField.get(client), player, fullStack);
                            JsonObject delta = new JsonObject();
                            delta.addProperty("dropped", true);
                            delta.addProperty("slot", dropSlot);
                            sendActionResult(command, "action_drop", "COMPLETED", 0, "dropped via game mode", "", delta);
                            log("MC_AI_AGENT_DROP tick=" + tickCount + " fullStack=" + fullStack + " dropped=true(via-gamemode)");
                        } else {
                            sendActionResult(command, "action_drop", "REJECTED", 0,
                                    "no mapped drop method", "UNSUPPORTED", new JsonObject());
                            log("MC_AI_AGENT_DROP_ERROR no mapped drop method");
                        }
                    } catch (Throwable failure) {
                        sendActionResult(command, "action_drop", "FAILED", 0,
                                String.valueOf(failure), "INTERNAL_ERROR", new JsonObject());
                        log("MC_AI_AGENT_DROP_ERROR " + failure);
                    }
                }
                case "action_interact" -> {
                    try {
                        if (gameModeInteract == null) {
                            sendActionResult(command, "action_interact", "REJECTED", 0,
                                    "no mapped interact method", "UNSUPPORTED", new JsonObject());
                            log("MC_AI_AGENT_INTERACT_ERROR no mapped interact method");
                            break;
                        }
                        if (!command.has("entityId")) {
                            sendActionResult(command, "action_interact", "REJECTED", 0,
                                    "missing entityId", "INVALID_ARGUMENT", new JsonObject());
                            log("MC_AI_AGENT_INTERACT_ERROR missing entityId");
                            break;
                        }
                        int entityId = command.get("entityId").getAsInt();
                        Object level = levelField.get(client);
                        if (level == null) {
                            sendActionResult(command, "action_interact", "FAILED", 0,
                                    "world not joined", "WORLD_NOT_JOINED", new JsonObject());
                            log("MC_AI_AGENT_INTERACT_ERROR world not joined");
                            break;
                        }
                        Object entity = levelGetEntity.invoke(level, entityId);
                        if (entity == null) {
                            JsonObject missing = new JsonObject();
                            missing.addProperty("entityId", entityId);
                            sendActionResult(command, "action_interact", "REJECTED", 0,
                                    "entity not found", "NOT_FOUND", missing);
                            log("MC_AI_AGENT_INTERACT_SKIP reason=entity-missing id=" + entityId);
                            break;
                        }
                        String handName = command.has("hand") ? command.get("hand").getAsString() : "main";
                        Object hand = "off".equalsIgnoreCase(handName) ? offHand : mainHand;
                        Object result;
                        if (interactArity == 4) {
                            Object entityHit = entityHitResultCtor.newInstance(entity);
                            result = gameModeInteract.invoke(gameModeField.get(client), player, entity, entityHit, hand);
                        } else {
                            result = gameModeInteract.invoke(gameModeField.get(client), player, entity, hand);
                        }
                        JsonObject delta = new JsonObject();
                        delta.addProperty("entityId", entityId);
                        delta.addProperty("hand", handName);
                        delta.addProperty("result", String.valueOf(result));
                        sendActionResult(command, "action_interact", "COMPLETED", 0,
                                "interact result=" + result, "", delta);
                        log("MC_AI_AGENT_INTERACT tick=" + tickCount + " entityId="
                                + entityId + " hand=" + handName + " result=" + result);
                    } catch (Throwable failure) {
                        sendActionResult(command, "action_interact", "FAILED", 0,
                                String.valueOf(failure), "INTERNAL_ERROR", new JsonObject());
                        log("MC_AI_AGENT_INTERACT_ERROR " + failure);
                    }
                }
                case "action_use_hold" -> {
                    try {
                        int ticks = command.has("ticks") ? command.get("ticks").getAsInt() : 40;
                        if (ticks < 1) ticks = 1;
                        if (ticks > 200) ticks = 200;
                        if (holdUseTicks > 0 || !holdUseRequestId.isEmpty()) {
                            abortHeldUse(client, player, "superseded by new action_use_hold", "CANCELLED");
                        }
                        String handName = command.has("hand") ? command.get("hand").getAsString() : "main";
                        holdUseHand = "off".equalsIgnoreCase(handName) ? offHand : mainHand;
                        holdUseTicks = ticks;
                        holdUseCount = 0;
                        holdUseRequestId = command.has("requestId") ? command.get("requestId").getAsString() : "";
                        holdUseActionName = "action_use_hold";
                        if (!holdUseRequestId.isEmpty()) {
                            JsonObject started = new JsonObject();
                            started.addProperty("requestId", holdUseRequestId);
                            started.addProperty("hand", handName);
                            started.addProperty("ticks", ticks);
                            sendActionResult(command, holdUseActionName, "STARTED", 0, "", "", started);
                        }
                        log("MC_AI_AGENT_USE_HOLD_STARTED tick=" + tickCount + " ticks=" + ticks + " hand=" + handName);
                    } catch (Throwable failure) {
                        String aborted = abortHeldUse(client, player, String.valueOf(failure), "INTERNAL_ERROR");
                        String cmdReq = command.has("requestId") ? command.get("requestId").getAsString() : "";
                        if (!cmdReq.isEmpty() && !cmdReq.equals(aborted)) {
                            sendActionResult(command, "action_use_hold", "FAILED", 0,
                                    String.valueOf(failure), "INTERNAL_ERROR", new JsonObject());
                        }
                        log("MC_AI_AGENT_USE_HOLD_ERROR " + failure);
                    }
                }
                case "action_cancel" -> {
                    try {
                        String targetRequestId = command.has("targetRequestId")
                                ? command.get("targetRequestId").getAsString() : "";
                        String requestedAction = command.has("action")
                                ? command.get("action").getAsString() : "";
                        String canonical = ActionReceipts.canonicalAction(requestedAction);
                        boolean nonCancellable = !requestedAction.isEmpty()
                                && !ActionReceipts.cancellableAction(requestedAction);
                        if (nonCancellable) {
                            JsonObject delta = new JsonObject();
                            delta.addProperty("action", requestedAction);
                            delta.addProperty("wasRunning", false);
                            sendActionResult(command, "action_cancel", "REJECTED", 0,
                                    "action " + requestedAction + " is instantaneous and cannot be cancelled",
                                    "NOT_CANCELLABLE", delta);
                            log("MC_AI_AGENT_CANCEL_REJECTED action=" + requestedAction + " reason=not-cancellable");
                            break;
                        }
                        boolean breakMatches = breaking && !"action_use_hold".equals(canonical)
                                && (targetRequestId.isEmpty()
                                || targetRequestId.equals(activeBreakRequestId));
                        boolean holdActive = holdUseTicks > 0 || !holdUseRequestId.isEmpty();
                        boolean holdMatches = holdActive && !"action_break".equals(canonical)
                                && (targetRequestId.isEmpty()
                                || targetRequestId.equals(holdUseRequestId));
                        String cancelledIds = "";
                        if (breakMatches) {
                            String id = cancelActiveBreak(client, "cancelled by action_cancel", "CANCELLED");
                            if (!id.isEmpty()) cancelledIds = id;
                        }
                        if (holdMatches) {
                            String id = abortHeldUse(client, player, "cancelled by action_cancel", "CANCELLED");
                            if (!id.isEmpty()) cancelledIds = cancelledIds.isEmpty() ? id : cancelledIds + "," + id;
                        }
                        JsonObject delta = new JsonObject();
                        delta.addProperty("wasRunning", breakMatches || holdMatches);
                        if (!requestedAction.isEmpty()) delta.addProperty("action", requestedAction);
                        if (!targetRequestId.isEmpty()) delta.addProperty("targetRequestId", targetRequestId);
                        if (!cancelledIds.isEmpty()) delta.addProperty("cancelledRequestId", cancelledIds);
                        sendActionResult(command, "action_cancel", "COMPLETED", 0, "", "", delta);
                        log("MC_AI_AGENT_CANCEL tick=" + tickCount
                                + " targetRequestId=" + targetRequestId
                                + " action=" + requestedAction
                                + " break=" + breakMatches + " hold=" + holdMatches
                                + " cancelled=" + cancelledIds);
                    } catch (Throwable failure) {
                        sendActionResult(command, "action_cancel", "FAILED", 0,
                                String.valueOf(failure), "INTERNAL_ERROR", new JsonObject());
                        log("MC_AI_AGENT_CANCEL_ERROR " + failure);
                    }
                }
                case "move_item", "inventory_move", "inventory_equip" ->
                        handleInventoryMoveCommand(client, player, command, type);
                case "click_container_slot" ->
                        handleClickContainerSlotCommand(client, player, command);
                case "close_screen" -> closeScreenAck(client, player, command);
                case "click_menu_button" -> handleClickMenuButton(client, player, command);
                case "anvil_rename" -> handleAnvilRename(player, command);
                case "player.respawn", "respawn_player" -> handleRespawn(player, command);
                case "shield.block", "shield_block" -> handleShieldBlock(player, command);
                case "game.mode", "set_game_mode" -> handleGameMode(client, player, command);
                case "trade.select", "trade_select" -> handleTradeSelect(client, player, command);
                case "beacon.effect", "beacon_effect" -> handleBeaconEffect(player, command);
                case "elytra.fly", "elytra_fly" -> handleElytraFly(player, command);
                case "open_inventory" -> {
                    Object screen = inventoryScreenCtor.newInstance(player);
                    setScreen.invoke(client, screen);
                    if (command.has("requestId")) {
                        sendActionResult(command, "open_inventory", "COMPLETED", 0, "", "", new JsonObject());
                    }
                }
                case "request_container" -> handleRequestContainer(player, command);
                case "request_inventory" -> handleRequestInventory(player, command);
                case "resync" -> {
                    tracker.resync(server, command.has("requestId") ? command.get("requestId").getAsString() : "",
                            worldToken, tickCount, server.droppedOutbound());
                    sendWorldState();
                }
                case "request_capabilities" -> handleCapabilityRequest(command);
                case "operation_request" -> handleOperationRequest(client, player, command);
                case "ping" -> {
                    JsonObject pong = new JsonObject();
                    pong.addProperty("type", "pong");
                    if (command.has("id")) {
                        pong.addProperty("id", command.get("id").getAsString());
                    }
                    server.send(pong);
                }
                default -> {
                    // unknown command types are ignored; protocol version is checked at handshake
                }
            }
        }
    }

    /** Advance the client-side block-breaking prediction started by {@code action_break}. */
    private static void tickBlockBreak(Object client, Object currentLevel, Object player) {
        if (!breaking && (activeBreakRequestId == null || activeBreakRequestId.isEmpty())) {
            return;
        }
        try {
            if (currentLevel == null || breakPos == null) {
                cancelActiveBreak(client, "world unavailable while breaking", "WORLD_NOT_JOINED");
                return;
            }
            Object gameMode = gameModeField.get(client);
            if (gameMode == null) {
                cancelActiveBreak(client, "game mode unavailable while breaking", "INTERNAL_ERROR");
                return;
            }
            gameModeContinueDestroy.invoke(gameMode, breakPos, breakFace);
            breakTicks++;
            Object state = getBlockState.invoke(currentLevel, breakPos);
            boolean air = (Boolean) blockStateIsAir.invoke(state);
            if (air || breakTicks >= 200) {
                // Always leave destroy state (isDestroying=false); startUseItem() refuses to
                // run while the game mode still thinks a block is being destroyed.
                try {
                    gameModeStopDestroy.invoke(gameMode);
                } catch (Throwable ignored) {
                    // best-effort abort
                }
                log("MC_AI_AGENT_BREAK_DONE tick=" + tickCount + " ticks=" + breakTicks
                        + " broken=" + air + " startTick=" + breakStartTick + " pos=" + breakPos
                        + " playerPos=" + (lastPlayerStateJson.has("x") ? lastPlayerStateJson.get("x") : "?")
                        + "," + (lastPlayerStateJson.has("y") ? lastPlayerStateJson.get("y") : "?")
                        + "," + (lastPlayerStateJson.has("z") ? lastPlayerStateJson.get("z") : "?"));
                if (air && breakPos != null) {
                    watchBreakPos = breakPos;
                    watchBreakTicks = 0;
                }
                String req = activeBreakRequestId == null ? "" : activeBreakRequestId;
                String action = activeBreakAction == null || activeBreakAction.isEmpty()
                        ? "action_break" : activeBreakAction;
                JsonObject delta = blockDeltaEvidence(state);
                int elapsed = (int) Math.max(0L, tickCount - breakStartTick);
                breaking = false;
                breakPos = null;
                breakFace = null;
                breakTicks = 0;
                activeBreakRequestId = null;
                activeBreakAction = "";
                breakBeforeBlockId = "";
                if (!req.isEmpty()) {
                    JsonObject cmd = new JsonObject();
                    cmd.addProperty("requestId", req);
                    sendActionResult(cmd, action, air ? "COMPLETED" : "FAILED",
                            elapsed, air ? "" : "block did not become air",
                            air ? "" : "TIMEOUT", delta);
                }
            }
        } catch (Throwable failure) {
            cancelActiveBreak(client, String.valueOf(failure), "INTERNAL_ERROR");
            log("MC_AI_AGENT_BREAK_ERROR " + failure);
        }
    }

    /** Detects a server block-update reverting a recently completed client-side break. */
    private static void watchBreakRevert(Object currentLevel) {
        if (watchBreakPos == null || currentLevel == null) return;
        try {
            Object state = getBlockState.invoke(currentLevel, watchBreakPos);
            boolean air = (Boolean) blockStateIsAir.invoke(state);
            watchBreakTicks++;
            if (!air) {
                log("MC_AI_AGENT_BREAK_REVERTED tick=" + tickCount + " afterTicks=" + watchBreakTicks
                        + " pos=" + watchBreakPos + " state=" + blockId(state));
                watchBreakPos = null;
            } else if (watchBreakTicks >= 20) {
                watchBreakPos = null;
            }
        } catch (Throwable failure) {
            watchBreakPos = null;
        }
    }

    private static void installInput(Object player, float forward, float sideways, boolean jump)
            throws Exception {
        installInput(player, forward, sideways, jump, false, false);
    }

    private static void installInput(Object player, float forward, float sideways, boolean jump,
                                     boolean sneak, boolean sprint) throws Exception {
        if (!inputOn) {
            originalInput = inputField.get(player);
            originalSprinting = (Boolean) isSprinting.invoke(player);
            inputOn = true;
        }
        Object injected = inputField.get(player);
        if (injected == originalInput || injected == null) {
            injected = inputClass.getDeclaredConstructor().newInstance();
            inputField.set(player, injected);
        }
        // Vanilla KeyboardInput.tick multiplies the movement impulses by the SNEAKING_SPEED
        // attribute while crouching/swimming. The injected base Input has a no-op tick, so apply
        // the same scale here or the real client would sneak at full walking speed.
        float movementScale = 1.0f;
        if (sneak) {
            try {
                double attribute = ((Number) getAttributeValue.invoke(player, sneakingSpeedAttribute)).doubleValue();
                if (Double.isFinite(attribute) && attribute > 0.0 && attribute <= 1.0) {
                    movementScale = (float) attribute;
                }
            } catch (Throwable ignored) {
                // keep vanilla default scale if the attribute cannot be read
            }
        }
        // Crouching cancels sprinting (vanilla sneak/sprint are mutually exclusive); keep the
        // injected sprint state consistent so sneak+sprint uses the 0.3 sneak speed and no
        // sprint-jump boost.
        boolean effectiveSprint = sprint && !sneak;
        if (inputKeyPresses != null) {
            // 26.3: Input record (forward, backward, left, right, jump, shift, sprint) +
            // ClientInput.moveVector (Vec2 x=strafe y=forward), the values applyInput() reads.
            Object keys = inputStateCtor.newInstance(forward > 0.0f, forward < 0.0f,
                    sideways < 0.0f, sideways > 0.0f, jump, sneak, effectiveSprint);
            inputKeyPresses.set(injected, keys);
            Object vec = vec2Ctor.newInstance(sideways * movementScale, forward * movementScale);
            inputMoveVector.set(injected, vec);
        } else {
            leftImpulseField.setFloat(injected, sideways * movementScale);
            forwardImpulseField.setFloat(injected, forward * movementScale);
            upField.setBoolean(injected, forward > 0.0f);
            jumpingField.setBoolean(injected, jump);
            shiftKeyDownField.setBoolean(injected, sneak);
        }
        injectedSprint = effectiveSprint;
        setSprinting.invoke(player, effectiveSprint);
        appliedForward = forward;
        appliedSideways = sideways;
        appliedJump = jump;
        appliedSneak = sneak;
        appliedSprint = effectiveSprint;
    }

    private static void restoreInput(Object player) throws Exception {
        if (inputOn && originalInput != null) {
            inputField.set(player, originalInput);
        }
        if (inputOn) {
            setSprinting.invoke(player, originalSprinting);
        }
        inputOn = false;
        injectedSprint = false;
        originalInput = null;
        appliedForward = 0.0f;
        appliedSideways = 0.0f;
        appliedJump = false;
        appliedSneak = false;
        appliedSprint = false;
    }

    /** Real per-tick motion inputs (gravity/step/jump/speed/slipperiness) or null when unavailable. */
    private static double[] sampleMotion(Object level, Object player) {
        try {
            double gravity = ((Number) getGravity.invoke(player)).doubleValue();
            double stepHeight = ((Number) maxUpStep.invoke(player)).doubleValue();
            double jumpVelocity = ((Number) getAttributeValue.invoke(player, jumpStrengthAttribute)).doubleValue();
            Object boost = getEffect.invoke(player, jumpEffectHolder);
            if (boost != null) {
                jumpVelocity += 0.1 * (((Number) getAmplifier.invoke(boost)).intValue() + 1);
            }
            double groundSpeed = ((Number) getAttributeValue.invoke(player, movementSpeedAttribute)).doubleValue();
            Object pos = getBlockPosBelow.invoke(player);
            int bx = ((Number) vec3iGetX.invoke(pos)).intValue();
            int bz = ((Number) vec3iGetZ.invoke(pos)).intValue();
            Object cache = getChunkSource.invoke(level);
            Object chunk = getChunk.invoke(cache, bx >> 4, bz >> 4, chunkStatusFull, false);
            if (chunk == null) {
                return null;
            }
            Object blockState = getBlockState.invoke(level, pos);
            Object block = blockStateGetBlock.invoke(blockState);
            double slipperiness = ((Number) blockGetFriction.invoke(block)).doubleValue();
            // Off-ground speeds are vanilla Player.getOffGroundSpeed() constants (sprint / walk).
            return new double[]{gravity, stepHeight, jumpVelocity, groundSpeed, slipperiness, 0.02, 0.025999999};
        } catch (Throwable failure) {
            return null;
        }
    }

    private static void sendPlayerState(double x, double y, double z, double vx, double vy, double vz,
                                        double yaw, double pitch, boolean ground, boolean controllable,
                                        double width, double height, boolean inWater, boolean inLava,
                                        boolean flying, boolean swimming, boolean passenger,
                                        boolean sneaking, boolean sprinting, double eyeHeight,
                                        double[] motionParams, Object player) {
        if (server == null || !server.isConnected()) {
            return;
        }
        JsonObject state = new JsonObject();
        state.addProperty("type", "player_state");
        state.addProperty("tick", tickCount);
        state.addProperty("x", x);
        state.addProperty("y", y);
        state.addProperty("z", z);
        state.addProperty("vx", vx);
        state.addProperty("vy", vy);
        state.addProperty("vz", vz);
        state.addProperty("yaw", yaw);
        state.addProperty("pitch", pitch);
        state.addProperty("onGround", ground);
        state.addProperty("controllable", controllable);
        state.addProperty("screen", controllable ? "" : lastScreenName);
        state.addProperty("width", width);
        state.addProperty("height", height);
        state.addProperty("inWater", inWater);
        state.addProperty("inLava", inLava);
        state.addProperty("flying", flying);
        state.addProperty("fallFlying", flying);
        try {
            if (getFallFlyingTicks != null) {
                state.addProperty("fallFlyingTicks", (Integer) getFallFlyingTicks.invoke(player));
            }
            if (livingIsSleeping != null) {
                state.addProperty("sleeping", (Boolean) livingIsSleeping.invoke(player));
            }
        } catch (Throwable failure) {
            // optional additive field
        }
        state.addProperty("swimming", swimming);
        state.addProperty("passenger", passenger);
        try {
            if (experienceLevelField != null && experienceProgressField != null && totalExperienceField != null) {
                state.addProperty("experienceLevel", experienceLevelField.getInt(player));
                state.addProperty("experienceProgress", experienceProgressField.getFloat(player));
                state.addProperty("totalExperience", totalExperienceField.getInt(player));
            }
        } catch (Throwable failure) {
            // optional additive fields; absence means unknown
        }
        try {
            if (gameModeGetPlayerMode != null && activeClient != null) {
                Object mode = gameModeGetPlayerMode.invoke(gameModeField.get(activeClient));
                if (mode != null) state.addProperty("gameMode", String.valueOf(mode).toLowerCase(Locale.ROOT));
            }
            if (livingIsBlocking != null) {
                state.addProperty("blocking", (Boolean) livingIsBlocking.invoke(player));
            }
        } catch (Throwable failure) {
            // optional additive fields
        }
        try {
            if (livingGetHealth != null) {
                state.addProperty("health", ((Number) livingGetHealth.invoke(player)).floatValue());
            }
            if (livingGetMaxHealth != null) {
                state.addProperty("maxHealth", ((Number) livingGetMaxHealth.invoke(player)).floatValue());
            }
            if (playerFoodDataField != null && foodDataGetFoodLevel != null) {
                Object food = playerFoodDataField.get(player);
                if (food != null) {
                    state.addProperty("foodLevel", ((Number) foodDataGetFoodLevel.invoke(food)).intValue());
                    if (foodDataGetSaturation != null) {
                        state.addProperty("saturation", ((Number) foodDataGetSaturation.invoke(food)).floatValue());
                    }
                }
            }
            if (entityGetAirSupply != null) {
                state.addProperty("airSupply", ((Number) entityGetAirSupply.invoke(player)).intValue());
            }
            if (entityGetMaxAirSupply != null) {
                state.addProperty("maxAirSupply", ((Number) entityGetMaxAirSupply.invoke(player)).intValue());
            }
            if (livingGetActiveEffects != null) {
                JsonArray effects = new JsonArray();
                for (Object instance : (Iterable<?>) livingGetActiveEffects.invoke(player)) {
                    if (instance == null) continue;
                    JsonObject effect = new JsonObject();
                    if (mobEffectInstanceGetEffect != null && holderValue != null
                            && mobEffectRegistry != null && registryGetKey != null) {
                        Object holder = mobEffectInstanceGetEffect.invoke(instance);
                        if (holder != null) {
                            Object type = holderValue.invoke(holder);
                            effect.addProperty("effect", String.valueOf(registryGetKey.invoke(mobEffectRegistry, type)));
                        }
                    }
                    if (mobEffectInstanceGetAmplifier != null) {
                        effect.addProperty("amplifier", ((Number) mobEffectInstanceGetAmplifier.invoke(instance)).intValue());
                    }
                    if (mobEffectInstanceGetDuration != null) {
                        effect.addProperty("duration", ((Number) mobEffectInstanceGetDuration.invoke(instance)).intValue());
                    }
                    effects.add(effect);
                }
                state.add("effects", effects);
            }
        } catch (Throwable failure) {
            // optional additive survival fields
        }
        try {
            if (activeClient != null) {
                Object level = levelField.get(activeClient);
                if (level != null) {
                    if (levelGetRainLevel != null) {
                        state.addProperty("rainLevel", ((Number) levelGetRainLevel.invoke(level, 1.0f)).floatValue());
                    }
                    if (levelGetThunderLevel != null) {
                        state.addProperty("thunderLevel", ((Number) levelGetThunderLevel.invoke(level, 1.0f)).floatValue());
                    }
                    if (levelGetDifficulty != null) {
                        Object difficulty = levelGetDifficulty.invoke(level);
                        if (difficulty != null) {
                            state.addProperty("difficulty", String.valueOf(difficulty).toLowerCase(Locale.ROOT));
                        }
                    }
                    if (levelGetDayTime != null) {
                        state.addProperty("timeOfDay", ((Number) levelGetDayTime.invoke(level)).longValue());
                    } else if (levelClockManager != null && levelRegistryAccess != null && registryGetOrThrow != null
                            && worldClocksOverworldKey != null && clockManagerGetInstance != null
                            && clockInstanceTotalTicks != null) {
                        Object registry = levelRegistryAccess.invoke(level);
                        Object holder = registryGetOrThrow.invoke(registry, worldClocksOverworldKey);
                        Object clockManager = levelClockManager.invoke(level);
                        Object clockInstance = clockManagerGetInstance.invoke(clockManager, holder);
                        long totalTicks = ((Number) clockInstanceTotalTicks.invoke(clockInstance)).longValue();
                        state.addProperty("timeOfDay", ((totalTicks % 24000L) + 24000L) % 24000L);
                    }
                }
            }
        } catch (Throwable failure) {
            // optional additive environment fields; absence means unknown (never fabricated)
            if (!envErrorLogged) {
                envErrorLogged = true;
                log("MC_AI_AGENT_ENV_ERROR " + failure.getClass().getName() + ": " + failure.getMessage());
            }
        }
        state.addProperty("sneaking", sneaking);
        state.addProperty("sprinting", sprinting);
        state.addProperty("eyeHeight", eyeHeight);
        // Applied input snapshot for real-client probes (tick-aligned with the state above).
        state.addProperty("inputActive", inputOn);
        state.addProperty("inputForward", appliedForward);
        state.addProperty("inputSideways", appliedSideways);
        state.addProperty("inputJump", appliedJump);
        state.addProperty("inputSneak", appliedSneak);
        state.addProperty("inputSprint", appliedSprint);
        if (motionParams != null) {
            state.addProperty("gravity", motionParams[0]);
            state.addProperty("stepHeight", motionParams[1]);
            state.addProperty("jumpVelocity", motionParams[2]);
            state.addProperty("groundSpeed", motionParams[3]);
            state.addProperty("groundSlipperiness", motionParams[4]);
            state.addProperty("airSpeed", motionParams[5]);
            state.addProperty("sprintAirSpeed", motionParams[6]);
        }
        state.addProperty("worldToken", worldToken);
        state.addProperty("dimension", dimension);
        lastPlayerStateJson = state.deepCopy();
        completePendingRespawn(state);
        completePendingTrade();
        server.send(state);
    }

    private static void updateWorld(Object level) throws Exception {
        if (level == lastLevel) {
            return;
        }
        lastLevel = level;
        if (level == null) {
            worldToken = "";
            dimension = "";
            return;
        }
        worldToken = "w-" + UUID.randomUUID();
        Object key = levelDimension.invoke(level);
        dimension = String.valueOf(resourceKeyLocation.invoke(key));
        minY = (Integer) getMinBuildHeight.invoke(level);
        maxY = maxYInclusive ? (Integer) getMaxBuildHeight.invoke(level)
                : (Integer) getMaxBuildHeight.invoke(level) - 1;
        tracker.onWorldChange(level);
        sendWorldState();
    }

    private static void sendWorldState() {
        if (server == null) {
            return;
        }
        JsonObject world = new JsonObject();
        world.addProperty("type", "world_state");
        world.addProperty("worldToken", worldToken);
        world.addProperty("dimension", dimension);
        world.addProperty("minY", minY);
        world.addProperty("maxY", maxY);
        world.addProperty("tick", tickCount);
        world.addProperty("environmentVersion", tracker.environmentVersion());
        world.addProperty("epoch", tracker.epoch());
        world.addProperty("reliableChunkVersions", tracker.reliable() && !hooksFailed);
        world.addProperty("droppedOutbound", server.droppedOutbound());
        System.out.println("MC_AI_AGENT_WORLD_STATE reliableChunkVersions="
                + (tracker.reliable() && !hooksFailed) + " droppedOutbound=" + server.droppedOutbound()
                + " epoch=" + tracker.epoch() + " hooksFailed=" + hooksFailed);
        server.send(world);
    }

    private static void resolve(Class<?> clientClass) throws Exception {
        if (resolved) {
            return;
        }
        ClassLoader loader = clientClass.getClassLoader();
        playerField = publicField(clientClass, required("minecraft.playerField"));
        if (MAPPING.getProperty("minecraft.screenField") != null) {
            screenField = publicField(clientClass, required("minecraft.screenField"));
        } else {
            // 26.3: screen lives in Minecraft.gui; screen() returns the current Screen.
            guiField = publicField(clientClass, required("minecraft.guiField"));
            guiScreen = guiField.getType().getMethod(required("gui.screen"));
        }
        levelField = publicField(clientClass, required("minecraft.levelField"));
        Class<?> blockUpdateClass = Class.forName(required("blockupdate.class"), false, loader);
        blockUpdateGetPos = blockUpdateClass.getMethod(required("blockupdate.getPos"));
        Class<?> sectionClass = Class.forName(required("sectionpacket.class"), false, loader);
        sectionRunUpdates = sectionClass.getMethod(required("sectionpacket.runUpdates"), java.util.function.BiConsumer.class);
        Class<?> chunkLoadClass = Class.forName(required("chunkloadpacket.class"), false, loader);
        chunkLoadGetX = chunkLoadClass.getMethod(required("chunkloadpacket.getX"));
        chunkLoadGetZ = chunkLoadClass.getMethod(required("chunkloadpacket.getZ"));
        Class<?> forgetClass = Class.forName(required("forgetpacket.class"), false, loader);
        forgetPosField = forgetClass.getDeclaredField(required("forgetpacket.posField"));
        forgetPosField.setAccessible(true);
        Class<?> chunkPosClass = Class.forName(required("chunkpos.class"), false, loader);
        chunkPosX = fieldAny(chunkPosClass, required("chunkpos.x"));
        chunkPosZ = fieldAny(chunkPosClass, required("chunkpos.z"));
        Class<?> levelClass = Class.forName(required("level.class"), false, loader);
        levelDimension = levelClass.getMethod(required("level.dimension"));
        Class<?> resourceKeyClass = Class.forName(required("resourcekey.class"), false, loader);
        resourceKeyLocation = resourceKeyClass.getMethod(required("resourcekey.location"));
        Class<?> heightClass = Class.forName(required("levelheight.class"), false, loader);
        if (MAPPING.getProperty("levelheight.getMaxY") != null) {
            getMinBuildHeight = heightClass.getMethod(required("levelheight.getMinY"));
            getMaxBuildHeight = heightClass.getMethod(required("levelheight.getMaxY"));
            maxYInclusive = true;
        } else {
            getMinBuildHeight = heightClass.getMethod(required("levelheight.getMinBuildHeight"));
            getMaxBuildHeight = heightClass.getMethod(required("levelheight.getMaxBuildHeight"));
        }
        Class<?> playerClass = playerField.getType();
        inputField = publicField(playerClass, required("localplayer.inputField"));
        inputClass = Class.forName(required("input.class"), true, loader);
        if (MAPPING.getProperty("input.keyPresses") == null) {
            leftImpulseField = publicField(inputClass, required("input.leftImpulse"));
            forwardImpulseField = publicField(inputClass, required("input.forwardImpulse"));
            upField = publicField(inputClass, required("input.up"));
            jumpingField = publicField(inputClass, required("input.jumping"));
            shiftKeyDownField = publicField(inputClass, required("input.shiftKeyDown"));
        } else {
            // 26.3: ClientInput.keyPresses (Input record) + ClientInput.moveVector (Vec2).
            inputKeyPresses = fieldAny(inputClass, required("input.keyPresses"));
            inputMoveVector = fieldAny(inputClass, required("input.moveVector"));
            Class<?> inputStateClass = Class.forName(required("inputstate.class"), true, loader);
            inputStateCtor = inputStateClass.getConstructor(boolean.class, boolean.class, boolean.class,
                    boolean.class, boolean.class, boolean.class, boolean.class);
            Class<?> vec2Class = Class.forName(required("inputstate.moveClass"), true, loader);
            vec2Ctor = vec2Class.getConstructor(float.class, float.class);
        }
        Class<?> entityClass = Class.forName(required("entity.class"), false, loader);
        getX = entityClass.getMethod(required("entity.getX"));
        getY = entityClass.getMethod(required("entity.getY"));
        getZ = entityClass.getMethod(required("entity.getZ"));
        getDeltaMovement = entityClass.getMethod(required("entity.getDeltaMovement"));
        getYRot = entityClass.getMethod(required("entity.getYRot"));
        getXRot = entityClass.getMethod(required("entity.getXRot"));
        onGround = entityClass.getMethod(required("entity.onGround"));
        isInWater = entityClass.getMethod(required("entity.isInWater"));
        isInLava = entityClass.getMethod(required("entity.isInLava"));
        Class<?> livingClass = Class.forName(required("livingentity.class"), false, loader);
        isFallFlying = livingClass.getMethod(required("livingentity.isFallFlying"));
        if (MAPPING.getProperty("livingentity.getFallFlyingTicks") != null) {
            getFallFlyingTicks = livingClass.getMethod(required("livingentity.getFallFlyingTicks"));
        }
        if (MAPPING.getProperty("livingentity.isSleeping") != null) {
            livingIsSleeping = livingClass.getMethod(required("livingentity.isSleeping"));
        }
        isSwimming = entityClass.getMethod(required("entity.isSwimming"));
        isPassenger = entityClass.getMethod(required("entity.isPassenger"));
        isCrouching = entityClass.getMethod(required("entity.isCrouching"));
        isSprinting = entityClass.getMethod(required("entity.isSprinting"));
        getBbWidth = entityClass.getMethod(required("entity.getBbWidth"));
        getBbHeight = entityClass.getMethod(required("entity.getBbHeight"));
        setYRot = entityClass.getMethod(required("entity.setYRot"), float.class);
        setXRot = entityClass.getMethod(required("entity.setXRot"), float.class);
        setSprinting = entityClass.getMethod(required("entity.setSprinting"), boolean.class);
        getEyeHeight = entityClass.getMethod(required("entity.getEyeHeight"));
        getGravity = entityClass.getMethod(required("entity.getGravity"));
        maxUpStep = entityClass.getMethod(required("entity.maxUpStep"));
        getBlockPosBelow = entityClass.getMethod(required("entity.getBlockPosBelowThatAffectsMyMovement"));
        Class<?> holderClass = Class.forName(required("holder.class"), false, loader);
        getAttributeValue = livingClass.getMethod(required("livingentity.getAttributeValue"), holderClass);
        getEffect = livingClass.getMethod(required("livingentity.getEffect"), holderClass);
        Class<?> attributesClass = Class.forName(required("attributes.class"), false, loader);
        jumpStrengthAttribute = attributesClass.getField(required("attributes.JUMP_STRENGTH")).get(null);
        movementSpeedAttribute = attributesClass.getField(required("attributes.MOVEMENT_SPEED")).get(null);
        sneakingSpeedAttribute = attributesClass.getField(required("attributes.SNEAKING_SPEED")).get(null);
        gameModeField = publicField(clientClass, required("minecraft.gameMode"));
        Class<?> gameModeClass = Class.forName(required("gamemode.class"), false, loader);
        debugEntityPackets = Boolean.parseBoolean(System.getProperty("mcai.agent.debugEntityPackets",
                System.getenv().getOrDefault("MCAI_AGENT_DEBUG_ENTITY_PACKETS", "false")));
        if (MAPPING.getProperty("level.getEntity") != null) {
            try {
                Class<?> levelCls = Class.forName(required("level.class"), false, loader);
                levelGetEntityForDiag = levelCls.getMethod(required("level.getEntity"), int.class);
            } catch (Throwable failure) {
                log("MC_AI_AGENT_LEVEL_GET_ENTITY_RESOLVE_ERROR " + failure);
            }
        }
        if (MAPPING.getProperty("removeentities.getEntityIds") != null) {
            try {
                Class<?> remCls = Class.forName(required("removeentities.class"), false, loader);
                // 26.x identity / 1.21.1 mapped: resolve by scanning named method if direct name fails.
                String remName = required("removeentities.getEntityIds");
                try {
                    removeEntitiesGetIds = remCls.getMethod(remName);
                } catch (NoSuchMethodException ignored) {
                    for (Method candidate : remCls.getMethods()) {
                        if (candidate.getName().equals(remName) && candidate.getParameterCount() == 0
                                && candidate.getReturnType().getName().contains("IntList")) {
                            removeEntitiesGetIds = candidate;
                            break;
                        }
                    }
                }
            } catch (Throwable failure) {
                log("MC_AI_AGENT_REMOVE_ENTITIES_RESOLVE_ERROR " + failure);
            }
        }
        if (MAPPING.getProperty("addentity.class") != null) {
            try {
                Class<?> addCls = Class.forName(required("addentity.class"), false, loader);
                if (MAPPING.getProperty("addentity.getId") != null)
                    addEntityGetId = addCls.getMethod(required("addentity.getId"));
                if (MAPPING.getProperty("addentity.getType") != null)
                    addEntityGetType = addCls.getMethod(required("addentity.getType"));
                if (MAPPING.getProperty("addentity.getX") != null)
                    addEntityGetX = addCls.getMethod(required("addentity.getX"));
                if (MAPPING.getProperty("addentity.getY") != null)
                    addEntityGetY = addCls.getMethod(required("addentity.getY"));
                if (MAPPING.getProperty("addentity.getZ") != null)
                    addEntityGetZ = addCls.getMethod(required("addentity.getZ"));
            } catch (Throwable failure) {
                log("MC_AI_AGENT_ADD_ENTITY_RESOLVE_ERROR " + failure);
            }
        }
        Class<?> handClass = Class.forName(required("interactionhand.class"), false, loader);
        Class<?> directionClass = Class.forName(required("direction.class"), false, loader);
        Class<?> blockHitResultClass = Class.forName(required("blockhitresult.class"), false, loader);
        Class<?> vec3Class2 = Class.forName(required("vec3.class"), false, loader);
        Class<?> blockPosClass2 = Class.forName(required("blockpos.class"), false, loader);
        Class<?> clientLevelClass2 = Class.forName(required("level.class"), false, loader);
        mainHand = handClass.getField(required("interactionhand.MAIN_HAND")).get(null);
        offHand = handClass.getField(required("interactionhand.OFF_HAND")).get(null);
        directionDown = directionClass.getField(required("direction.DOWN")).get(null);
        directionUp = directionClass.getField(required("direction.UP")).get(null);
        directionNorth = directionClass.getField(required("direction.NORTH")).get(null);
        directionSouth = directionClass.getField(required("direction.SOUTH")).get(null);
        directionWest = directionClass.getField(required("direction.WEST")).get(null);
        directionEast = directionClass.getField(required("direction.EAST")).get(null);
        blockHitResultCtor = blockHitResultClass.getConstructor(vec3Class2, directionClass, blockPosClass2, boolean.class);
        vec3Ctor = vec3Class2.getConstructor(double.class, double.class, double.class);
        blockPosCtor = blockPosClass2.getConstructor(int.class, int.class, int.class);
        levelGetEntity = clientLevelClass2.getMethod(required("level.getEntity"), int.class);
        if (MAPPING.getProperty("level.getDayTime") != null) {
            levelGetDayTime = clientLevelClass2.getMethod(required("level.getDayTime"));
        }
        if (MAPPING.getProperty("level.getRainLevel") != null) {
            levelGetRainLevel = clientLevelClass2.getMethod(required("level.getRainLevel"), float.class);
        }
        if (MAPPING.getProperty("level.getThunderLevel") != null) {
            levelGetThunderLevel = clientLevelClass2.getMethod(required("level.getThunderLevel"), float.class);
        }
        if (MAPPING.getProperty("level.getDifficulty") != null) {
            levelGetDifficulty = clientLevelClass2.getMethod(required("level.getDifficulty"));
        }
        if (MAPPING.getProperty("level.clockManager") != null) {
            levelClockManager = clientLevelClass2.getMethod(required("level.clockManager"));
            if (levelRegistryAccess == null && MAPPING.getProperty("level.registryAccess") != null) {
                levelRegistryAccess = clientLevelClass2.getMethod(required("level.registryAccess"));
            }
            Class<?> clockHolderClass = Class.forName(required("holder.class"), false, loader);
            for (Method m : levelClockManager.getReturnType().getMethods()) {
                if (m.getName().equals(required("clockmanager.getInstance"))
                        && m.getParameterCount() == 1 && m.getParameterTypes()[0].isAssignableFrom(clockHolderClass)) {
                    clockManagerGetInstance = m;
                    break;
                }
            }
            if (clockManagerGetInstance != null && MAPPING.getProperty("clockinstance.totalTicks") != null) {
                clockInstanceTotalTicks = clockManagerGetInstance.getReturnType()
                        .getMethod(required("clockinstance.totalTicks"));
            }
            Class<?> wcClass = Class.forName(required("worldclocks.class"), false, loader);
            worldClocksOverworldKey = wcClass.getField(required("worldclocks.OVERWORLD")).get(null);
            if (MAPPING.getProperty("registry.getOrThrow") != null && levelRegistryAccess != null) {
                for (Method m : levelRegistryAccess.getReturnType().getMethods()) {
                    if (m.getName().equals(required("registry.getOrThrow"))
                            && m.getParameterCount() == 1
                            && "ResourceKey".equals(m.getParameterTypes()[0].getSimpleName())) {
                        registryGetOrThrow = m;
                        break;
                    }
                }
            }
            log("MC_AI_AGENT_ENV_DIAG dayTime=" + (levelGetDayTime != null)
                    + " clockManager=" + (levelClockManager != null)
                    + " registryAccess=" + (levelRegistryAccess != null)
                    + " getOrThrow=" + (registryGetOrThrow != null)
                    + " worldClockKey=" + (worldClocksOverworldKey != null)
                    + " getInstance=" + (clockManagerGetInstance != null)
                    + " totalTicks=" + (clockInstanceTotalTicks != null));
        }
        Class<?> playerClass2 = Class.forName(required("player.class"), false, loader);
        inventoryScreenClass = Class.forName(required("inventoryscreen.class"), false, loader);
        inventoryScreenCtor = inventoryScreenClass.getConstructor(playerClass2);
        containerMenuField = publicField(playerClass2, required("player.containerMenu"));
        Class<?> containerMenuClass = Class.forName(required("containermenu.class"), false, loader);
        containerMenuSlotsField = publicField(containerMenuClass, required("containermenu.slots"));
        if (MAPPING.getProperty("containermenu.containerId") != null) {
            containerMenuIdField = fieldAny(containerMenuClass, required("containermenu.containerId"));
        }
        Class<?> slotClass = Class.forName(required("slot.class"), false, loader);
        slotGetItem = slotClass.getMethod(required("slot.getItem"));
        closeContainer = playerClass2.getDeclaredMethod(required("player.closeContainer"));
        closeContainer.setAccessible(true);
        Class<?> screenClass = screenField != null ? screenField.getType() : guiScreen.getReturnType();
        setScreen = clientClass.getMethod(required("minecraft.setScreen"), screenClass);
        if (MAPPING.getProperty("minecraft.startUseItem") != null) {
            startUseItem = clientClass.getDeclaredMethod(required("minecraft.startUseItem"));
            startUseItem.setAccessible(true);
        }
        if (MAPPING.getProperty("minecraft.hitResultField") != null) {
            hitResultField = fieldAny(clientClass, required("minecraft.hitResultField"));
        }
        if (MAPPING.getProperty("gamemode.ensureHasSentCarriedItem") != null) {
            gameModeEnsureCarried = gameModeClass.getDeclaredMethod(
                    required("gamemode.ensureHasSentCarriedItem"));
            gameModeEnsureCarried.setAccessible(true);
        }
        if (MAPPING.getProperty("gamemode.carriedIndexField") != null) {
            gameModeCarriedIndexField = fieldAny(gameModeClass, required("gamemode.carriedIndexField"));
        }
        if (MAPPING.getProperty("minecraft.optionsField") != null && MAPPING.getProperty("options.keyUse") != null
                && MAPPING.getProperty("keymapping.setDown") != null) {
            optionsField = fieldAny(clientClass, required("minecraft.optionsField"));
            Class<?> optionsClass = optionsField.getType();
            optionsKeyUseField = fieldAny(optionsClass, required("options.keyUse"));
            Class<?> keyMappingClass = Class.forName(required("keymapping.class"), false, loader);
            keyMappingSetDown = keyMappingClass.getMethod(required("keymapping.setDown"), boolean.class);
        }
        if (MAPPING.getProperty("gamemode.isDestroying") != null) {
            gameModeIsDestroying = gameModeClass.getMethod(required("gamemode.isDestroying"));
        }
        if (MAPPING.getProperty("localplayer.isHandsBusy") != null) {
            localPlayerIsHandsBusy = playerField.getType().getMethod(required("localplayer.isHandsBusy"));
        }
        if (MAPPING.getProperty("localplayer.isUsingItem") != null) {
            localPlayerIsUsingItem = playerField.getType().getMethod(required("localplayer.isUsingItem"));
        }
        if (MAPPING.getProperty("localplayer.getUseItemRemainingTicks") != null) {
            localPlayerUseRemaining = playerField.getType().getMethod(
                    required("localplayer.getUseItemRemainingTicks"));
        }
        containerScreenClass = Class.forName(required("containerscreen.class"), false, loader);
        gameModeUseItem = gameModeClass.getMethod(required("gamemode.useItem"), playerClass2, handClass);
        gameModeUseItemOn = gameModeClass.getMethod(required("gamemode.useItemOn"),
                playerField.getType(), handClass, blockHitResultClass);
        Class<?> entityClass2 = Class.forName(required("entity.class"), false, loader);
        gameModeAttack = gameModeClass.getMethod(required("gamemode.attack"), playerClass2, entityClass2);
        gameModeStartDestroy = gameModeClass.getMethod(required("gamemode.startDestroyBlock"),
                blockPosClass2, directionClass);
        gameModeContinueDestroy = gameModeClass.getMethod(required("gamemode.continueDestroyBlock"),
                blockPosClass2, directionClass);
        gameModeStopDestroy = gameModeClass.getMethod(required("gamemode.stopDestroyBlock"));
        if (MAPPING.getProperty("localplayer.drop") != null) {
            playerDrop = playerField.getType().getMethod(required("localplayer.drop"), boolean.class);
        }
        if (MAPPING.getProperty("localplayer.startUsingItem") != null) {
            localPlayerStartUsing = playerField.getType().getMethod(
                    required("localplayer.startUsingItem"), handClass);
        }
        if (MAPPING.getProperty("gamemode.dropItem") != null) {
            gameModeDropItem = gameModeClass.getMethod(required("gamemode.dropItem"), playerField.getType(), boolean.class);
        }
        if (MAPPING.getProperty("gamemode.click") != null) {
            Class<?> clickTypeClass = Class.forName(required("containerinput.class"), false, loader);
            for (String name : new String[]{"PICKUP", "QUICK_MOVE", "SWAP", "CLONE", "THROW",
                    "QUICK_CRAFT", "PICKUP_ALL"}) {
                String key = "containerinput." + name;
                if (MAPPING.getProperty(key) != null) {
                    CONTAINER_INPUTS.put(name, clickTypeClass.getField(required(key)).get(null));
                }
            }
            containerInputPickup = CONTAINER_INPUTS.get("PICKUP");
            gameModeClick = gameModeClass.getMethod(required("gamemode.click"),
                    int.class, int.class, int.class, clickTypeClass, playerClass2);
        }
        if (MAPPING.getProperty("gamemode.releaseUsingItem") != null) {
            gameModeReleaseUsing = gameModeClass.getMethod(required("gamemode.releaseUsingItem"), playerClass2);
        }
        if (MAPPING.getProperty("gamemode.clickMenuButton") != null) {
            gameModeClickButton = gameModeClass.getMethod(required("gamemode.clickMenuButton"), int.class, int.class);
        }
        if (MAPPING.getProperty("receivingscreen.class") != null) {
            receivingLevelScreenClass = Class.forName(required("receivingscreen.class"), false, loader);
        }
        if (MAPPING.getProperty("clientcommand.class") != null && MAPPING.getProperty("clientcommand.action") != null
                && MAPPING.getProperty("clientcommand.PERFORM_RESPAWN") != null) {
            Class<?> ccClass = Class.forName(required("clientcommand.class"), false, loader);
            Class<?> ccaClass = Class.forName(required("clientcommand.action"), false, loader);
            respawnAction = ccaClass.getField(required("clientcommand.PERFORM_RESPAWN")).get(null);
            respawnPacketCtor = ccClass.getConstructor(ccaClass);
        }
        if (MAPPING.getProperty("packetlistener.sendCommand") != null) {
            Class<?> plc = Class.forName(required("packetlistener.class"), false, loader);
            packetListenerSendCommand = plc.getMethod(required("packetlistener.sendCommand"), String.class);
        }
        if (MAPPING.getProperty("gamemode.getPlayerMode") != null) {
            gameModeGetPlayerMode = gameModeClass.getMethod(required("gamemode.getPlayerMode"));
        }
        if (MAPPING.getProperty("livingentity.isBlocking") != null) {
            Class<?> livingCls = Class.forName(required("livingentity.class"), false, loader);
            livingIsBlocking = livingCls.getMethod(required("livingentity.isBlocking"));
        }
        if (MAPPING.getProperty("serverboundplayercommandpacket.class") != null
                && MAPPING.getProperty("serverboundplayercommandpacket.ctor") != null) {
            try {
                Class<?> pcp = Class.forName(required("serverboundplayercommandpacket.class"), false, loader);
                Class<?> act = Class.forName(required("playercommandaction.class"), false, loader);
                Class<?> entityCls = Class.forName(required("entity.class"), false, loader);
                playerCommandPacketCtor = pcp.getConstructor(entityCls, act);
                startFallFlyingAction = act.getField(required("playercommandaction.START_FALL_FLYING")).get(null);
            } catch (Throwable failure) {
                log("MC_AI_AGENT_PLAYER_COMMAND_PACKET_RESOLVE_ERROR " + failure);
            }
        }
        if (MAPPING.getProperty("serverboundsetbeaconpacket.class") != null
                && MAPPING.getProperty("serverboundsetbeaconpacket.ctor") != null) {
            try {
                Class<?> pkt = Class.forName(required("serverboundsetbeaconpacket.class"), false, loader);
                beaconPacketCtor = pkt.getConstructor(java.util.Optional.class, java.util.Optional.class);
                Class<?> effects = Class.forName(required("mobeffects.class"), false, loader);
                beaconSpeedEffect = effects.getField(required("mobeffects.speed")).get(null);
            } catch (Throwable failure) {
                log("MC_AI_AGENT_BEACON_PACKET_RESOLVE_ERROR " + failure);
            }
        }
        if (MAPPING.getProperty("blockplacecontext.class") != null
                && MAPPING.getProperty("blockplacecontext.ctor") != null) {
            try {
                Class<?> bpcClass = Class.forName(required("blockplacecontext.class"), false, loader);
                Class<?> handClassB = Class.forName(required("interactionhand.class"), false, loader);
                Class<?> itemStackClass = Class.forName(required("itemstack.class"), false, loader);
                Class<?> playerClassB = playerField.getType();
                for (Constructor<?> candidate : bpcClass.getConstructors()) {
                    Class<?>[] params = candidate.getParameterTypes();
                    if (params.length == 4 && params[0].isAssignableFrom(playerClassB)
                            && params[1] == handClassB && params[2] == itemStackClass
                            && params[3] == blockHitResultClass) {
                        blockPlaceContextCtor = candidate;
                        break;
                    }
                }
                if (blockPlaceContextCtor == null) {
                    throw new NoSuchMethodException("BlockPlaceContext ctor(Player,Hand,ItemStack,BlockHitResult)");
                }
                blockPlaceContextCanPlace = bpcClass.getMethod(required("blockplacecontext.canPlace"));
                blockPlaceContextGetClickedPos = bpcClass.getMethod(required("blockplacecontext.getClickedPos"));
                if (MAPPING.getProperty("blockitem.class") != null) {
                    blockItemClass = Class.forName(required("blockitem.class"), false, loader);
                    Method gps = blockItemClass.getDeclaredMethod(required("blockitem.getPlacementState"), bpcClass);
                    gps.setAccessible(true);
                    blockItemGetPlacementState = gps;
                    blockItemUpdatePlacementContext = blockItemClass.getMethod(
                            required("blockitem.updatePlacementContext"), bpcClass);
                    if (MAPPING.getProperty("blockitem.canPlace") != null) {
                        blockItemCanPlace = blockItemClass.getMethod(required("blockitem.canPlace"),
                                bpcClass, Class.forName(required("blockstate.class"), false, loader));
                    }
                }
                try {
                    if (MAPPING.getProperty("level.entitiesForRendering") != null) {
                        levelEntitiesForRendering = levelField.getType().getMethod(
                                required("level.entitiesForRendering"));
                    }
                    Class<?> entDiagClass = Class.forName(required("entity.class"), false, loader);
                    if (MAPPING.getProperty("entity.getX") != null) {
                        entityGetX = entDiagClass.getMethod(required("entity.getX"));
                        entityGetY = entDiagClass.getMethod(required("entity.getY"));
                        entityGetZ = entDiagClass.getMethod(required("entity.getZ"));
                    }
                } catch (Throwable failure) {
                    log("MC_AI_AGENT_PLACE_DIAG_ENTITY_RESOLVE_ERROR " + failure);
                }
                if (MAPPING.getProperty("featureelement.isEnabled") != null) {
                    featureElementIsEnabled = Class.forName(required("featureelement.class"), false, loader)
                            .getMethod(required("featureelement.isEnabled"),
                                    Class.forName(required("featureflagset.class"), false, loader));
                }
                if (MAPPING.getProperty("level.enabledFeatures") != null) {
                    levelEnabledFeatures = levelClass.getMethod(required("level.enabledFeatures"));
                }
            } catch (Throwable failure) {
                log("MC_AI_AGENT_PLACE_DIAG_RESOLVE_ERROR " + failure);
            }
        }
        if (MAPPING.getProperty("level.isInValidBounds") != null) {
            levelIsInValidBounds = levelClass.getMethod(required("level.isInValidBounds"),
                    Class.forName(required("blockpos.class"), false, loader));
        }
        if (MAPPING.getProperty("item.getPlayerPOVHitResult") != null
                && MAPPING.getProperty("clipcontextfluid.class") != null
                && MAPPING.getProperty("clipcontextfluid.ANY") != null) {
            try {
                Class<?> itemCls = Class.forName(required("item.class"), false, loader);
                Class<?> fluidCls = Class.forName(required("clipcontextfluid.class"), false, loader);
                String povName = required("item.getPlayerPOVHitResult");
                // getPlayerPOVHitResult(Level, Player, ClipContext.Fluid): resolve by name/arity
                // instead of ClientLevel/LocalPlayer concrete classes.
                for (Method candidate : itemCls.getMethods()) {
                    if (candidate.getName().equals(povName) && candidate.getParameterCount() == 3
                            && java.lang.reflect.Modifier.isStatic(candidate.getModifiers())) {
                        itemGetPlayerPovHitResult = candidate;
                        break;
                    }
                }
                clipFluidAny = fluidCls.getField(required("clipcontextfluid.ANY")).get(null);
            } catch (Throwable failure) {
                log("MC_AI_AGENT_POV_RAY_RESOLVE_ERROR " + failure);
                itemGetPlayerPovHitResult = null;
                clipFluidAny = null;
            }
        }
        if (MAPPING.getProperty("merchantmenu.class") != null) {
            merchantMenuClass = Class.forName(required("merchantmenu.class"), false, loader);
            merchantGetOffers = merchantMenuClass.getMethod(required("merchantmenu.getOffers"));
            merchantGetTraderLevel = merchantMenuClass.getMethod(required("merchantmenu.getTraderLevel"));
            merchantGetTraderXp = merchantMenuClass.getMethod(required("merchantmenu.getTraderXp"));
            Class<?> offerClass = Class.forName(required("merchantoffer.class"), false, loader);
            merchantCostA = offerClass.getMethod(required("merchantoffer.getCostA"));
            merchantCostB = offerClass.getMethod(required("merchantoffer.getCostB"));
            merchantResult = offerClass.getMethod(required("merchantoffer.getResult"));
            merchantUses = offerClass.getMethod(required("merchantoffer.getUses"));
            merchantMaxUses = offerClass.getMethod(required("merchantoffer.getMaxUses"));
            merchantOutOfStock = offerClass.getMethod(required("merchantoffer.isOutOfStock"));
        }
        if (MAPPING.getProperty("level.getWorldBorder") != null) {
            levelGetWorldBorder = levelClass.getMethod(required("level.getWorldBorder"));
        }
        if (MAPPING.getProperty("worldborder.class") != null && MAPPING.getProperty("worldborder.isWithinBounds") != null) {
            Class<?> wbCls = Class.forName(required("worldborder.class"), false, loader);
            Class<?> bpCls = Class.forName(required("blockpos.class"), false, loader);
            worldBorderIsWithinBounds = wbCls.getMethod(required("worldborder.isWithinBounds"), bpCls);
        }
        if (MAPPING.getProperty("packetlistener.isFeatureEnabled") != null) {
            Class<?> ffCls = Class.forName(required("featureflagset.class"), false, loader);
            packetListenerIsFeatureEnabled = Class.forName(required("packetlistener.class"), false, loader)
                    .getMethod(required("packetlistener.isFeatureEnabled"), ffCls);
        }
        if (MAPPING.getProperty("block.requiredFeatures") != null) {
            try {
                blockRequiredFeatures = Class.forName(required("block.class"), false, loader)
                        .getMethod(required("block.requiredFeatures"));
            } catch (NoSuchMethodException missingOnBlock) {
                blockRequiredFeatures = Class.forName(required("featureelement.class"), false, loader)
                        .getMethod(required("block.requiredFeatures"));
            }
        }
        if (MAPPING.getProperty("localplayer.hasPermissions") != null) {
            Class<?> lpCls = Class.forName(required("localplayer.class"), false, loader);
            localHasPermissions = lpCls.getMethod(required("localplayer.hasPermissions"), int.class);
        }
        if (MAPPING.getProperty("anvilmenu.class") != null && MAPPING.getProperty("anvilmenu.setItemName") != null) {
            anvilMenuClass = Class.forName(required("anvilmenu.class"), false, loader);
            anvilSetItemName = anvilMenuClass.getMethod(required("anvilmenu.setItemName"), String.class);
            if (MAPPING.getProperty("serverboundrenameitempacket.class") != null
                    && MAPPING.getProperty("localplayer.connection") != null
                    && MAPPING.getProperty("packetlistener.send") != null) {
                Class<?> renameClass = Class.forName(required("serverboundrenameitempacket.class"), false, loader);
                renameItemPacketCtor = renameClass.getConstructor(String.class);
                Class<?> lpClass = Class.forName(required("localplayer.class"), false, loader);
                localPlayerConnectionField = fieldAny(lpClass, required("localplayer.connection"));
                Class<?> plClass = Class.forName(required("packetlistener.class"), false, loader);
                Class<?> packetClass = Class.forName(required("packet.class"), false, loader);
                packetListenerSend = plClass.getMethod(required("packetlistener.send"), packetClass);
            }
        }
        String registryAccessMethod = MAPPING.getProperty("registryaccess.registryOrThrow");
        if (registryAccessMethod == null) registryAccessMethod = MAPPING.getProperty("registryaccess.lookupOrThrow");
        if (MAPPING.getProperty("level.registryAccess") != null
                && MAPPING.getProperty("registryaccess.class") != null
                && registryAccessMethod != null
                && MAPPING.getProperty("idmap.class") != null
                && MAPPING.getProperty("idmap.byId") != null
                && MAPPING.getProperty("registries.ENCHANTMENT") != null) {
            Class<?> survivalLevelClass = Class.forName(required("worldlevel.class"), false, loader);
            levelRegistryAccess = survivalLevelClass.getMethod(required("level.registryAccess"));
            Class<?> raClass = Class.forName(required("registryaccess.class"), false, loader);
            Class<?> rkClass = Class.forName(required("resourcekey.class"), false, loader);
            registryAccessRegistryOrThrow = raClass.getMethod(registryAccessMethod, rkClass);
            Class<?> idMapClass = Class.forName(required("idmap.class"), false, loader);
            idMapById = idMapClass.getMethod(required("idmap.byId"), int.class);
            Class<?> registriesClass = Class.forName(required("registries.class"), false, loader);
            enchantmentResourceKey = registriesClass.getField(required("registries.ENCHANTMENT")).get(null);
        }
        if (MAPPING.getProperty("enchantmentmenu.class") != null) {
            enchantmentMenuClass = Class.forName(required("enchantmentmenu.class"), false, loader);
            if (MAPPING.getProperty("enchantmentmenu.costs") != null) {
                enchantCostsField = fieldAny(enchantmentMenuClass, required("enchantmentmenu.costs"));
            }
            if (MAPPING.getProperty("enchantmentmenu.enchantClue") != null) {
                enchantClueField = fieldAny(enchantmentMenuClass, required("enchantmentmenu.enchantClue"));
            }
            if (MAPPING.getProperty("enchantmentmenu.levelClue") != null) {
                enchantLevelClueField = fieldAny(enchantmentMenuClass, required("enchantmentmenu.levelClue"));
            }
        }
        if (MAPPING.getProperty("gamemode.interact") != null) {
            Class<?> interactEntityClass = Class.forName(required("entity.class"), false, loader);
            interactArity = MAPPING.getProperty("gamemode.interact.arity") == null ? 3
                    : Integer.parseInt(MAPPING.getProperty("gamemode.interact.arity"));
            if (interactArity == 4) {
                Class<?> entityHitResultClass = Class.forName(required("entityhitresult.class"), false, loader);
                entityHitResultCtor = entityHitResultClass.getConstructor(interactEntityClass);
                gameModeInteract = gameModeClass.getMethod(required("gamemode.interact"),
                        playerClass2, interactEntityClass, entityHitResultClass, handClass);
            } else {
                gameModeInteract = gameModeClass.getMethod(required("gamemode.interact"),
                        playerClass2, interactEntityClass, handClass);
            }
        }
        getInventory = playerClass2.getMethod(required("player.getInventory"));
        if (MAPPING.getProperty("player.experienceLevel") != null
                && MAPPING.getProperty("player.experienceProgress") != null
                && MAPPING.getProperty("player.totalExperience") != null) {
            experienceLevelField = fieldAny(playerClass2, required("player.experienceLevel"));
            experienceProgressField = fieldAny(playerClass2, required("player.experienceProgress"));
            totalExperienceField = fieldAny(playerClass2, required("player.totalExperience"));
        }
        Class<?> inventoryClass = Class.forName(required("inventory.class"), false, loader);
        inventoryItemsField = fieldAny(inventoryClass, required("inventory.items"));
        inventorySelectedField = fieldAny(inventoryClass, required("inventory.selected"));
        Class<?> itemStackClass = Class.forName(required("itemstack.class"), false, loader);
        stackGetItem = itemStackClass.getMethod(required("itemstack.getItem"));
        stackGetCount = itemStackClass.getMethod(required("itemstack.getCount"));
        stackIsEmpty = itemStackClass.getMethod(required("itemstack.isEmpty"));
        if (MAPPING.getProperty("itemstack.getDamageValue") != null) {
            itemStackGetDamage = itemStackClass.getMethod(required("itemstack.getDamageValue"));
        }
        if (MAPPING.getProperty("itemstack.getMaxDamage") != null) {
            itemStackGetMaxDamage = itemStackClass.getMethod(required("itemstack.getMaxDamage"));
        }
        if (MAPPING.getProperty("itemstack.getEnchantments") != null
                && MAPPING.getProperty("itemenchantments.entrySet") != null
                && MAPPING.getProperty("enchantment.description") != null
                && MAPPING.getProperty("holder.value") != null
                && MAPPING.getProperty("component.getString") != null) {
            itemStackGetEnchantments = itemStackClass.getMethod(required("itemstack.getEnchantments"));
            Class<?> ieClass = Class.forName(required("itemenchantments.class"), false, loader);
            itemEnchantmentsEntrySet = ieClass.getMethod(required("itemenchantments.entrySet"));
            Class<?> enchClass = Class.forName(required("enchantment.class"), false, loader);
            enchantmentDescription = enchClass.getMethod(required("enchantment.description"));
            Class<?> compClass = Class.forName(required("component.class"), false, loader);
            componentGetString = compClass.getMethod(required("component.getString"));
        }
        String componentGetMethodKey = MAPPING.getProperty("datacomponentmap.get") != null
                ? "datacomponentmap.get" : "datacomponentgetter.get";
        String componentGetClassKey = MAPPING.getProperty("datacomponentmap.get") != null
                ? "datacomponentmap.class" : "datacomponentgetter.class";
        if (MAPPING.getProperty("itemstack.getComponents") != null
                && MAPPING.getProperty(componentGetMethodKey) != null
                && MAPPING.getProperty("datacomponents.CUSTOM_NAME") != null
                && MAPPING.getProperty("component.getString") != null) {
            itemStackGetComponents = itemStackClass.getMethod(required("itemstack.getComponents"));
            Class<?> dcmClass = Class.forName(required(componentGetClassKey), false, loader);
            Class<?> dctClass = Class.forName(required("datacomponenttype.class"), false, loader);
            dataComponentMapGet = dcmClass.getMethod(required(componentGetMethodKey), dctClass);
            Class<?> dcClass = Class.forName(required("datacomponents.class"), false, loader);
            customNameComponentType = dcClass.getField(required("datacomponents.CUSTOM_NAME")).get(null);
            if (componentGetString == null) {
                Class<?> compClass = Class.forName(required("component.class"), false, loader);
                componentGetString = compClass.getMethod(required("component.getString"));
            }
        }
        // Resolve and report each component helper independently. Do not tie holderValue
        // to the mob-effect branch or the enchant branch to a chain of conditions: a single
        // missing/unresolved helper must be visible in logs and must not silently disable
        // enchantments/customName emission.
        try {
            if (holderValue == null && MAPPING.getProperty("holder.value") != null) {
                Class<?> holderClassForComponent = Class.forName(required("holder.class"), false, loader);
                holderValue = holderClassForComponent.getMethod(required("holder.value"));
            }
            if (itemStackGetEnchantments == null && MAPPING.getProperty("itemstack.getEnchantments") != null) {
                itemStackGetEnchantments = itemStackClass.getMethod(required("itemstack.getEnchantments"));
            }
            if (itemEnchantmentsEntrySet == null && MAPPING.getProperty("itemenchantments.entrySet") != null) {
                Class<?> ieClass = Class.forName(required("itemenchantments.class"), false, loader);
                itemEnchantmentsEntrySet = ieClass.getMethod(required("itemenchantments.entrySet"));
            }
            if (enchantmentDescription == null && MAPPING.getProperty("enchantment.description") != null) {
                Class<?> enchClass = Class.forName(required("enchantment.class"), false, loader);
                enchantmentDescription = enchClass.getMethod(required("enchantment.description"));
            }
            if (componentGetString == null && MAPPING.getProperty("component.getString") != null) {
                Class<?> compClass = Class.forName(required("component.class"), false, loader);
                componentGetString = compClass.getMethod(required("component.getString"));
            }
            log("MC_AI_AGENT_COMPONENT_RESOLVE damage=" + (itemStackGetDamage != null)
                    + " max=" + (itemStackGetMaxDamage != null)
                    + " ench=" + (itemStackGetEnchantments != null)
                    + " entry=" + (itemEnchantmentsEntrySet != null)
                    + " desc=" + (enchantmentDescription != null)
                    + " holder=" + (holderValue != null)
                    + " str=" + (componentGetString != null));
        } catch (Throwable componentResolveFailure) {
            log("MC_AI_AGENT_COMPONENT_RESOLVE_ERROR " + componentResolveFailure);
        }
        Class<?> survivalLivingClass = Class.forName(required("livingentity.class"), false, loader);
        if (MAPPING.getProperty("livingentity.getHealth") != null) {
            livingGetHealth = survivalLivingClass.getMethod(required("livingentity.getHealth"));
        }
        if (MAPPING.getProperty("livingentity.getMaxHealth") != null) {
            livingGetMaxHealth = survivalLivingClass.getMethod(required("livingentity.getMaxHealth"));
        }
        if (MAPPING.getProperty("livingentity.getActiveEffects") != null) {
            livingGetActiveEffects = survivalLivingClass.getMethod(required("livingentity.getActiveEffects"));
        }
        Class<?> entityClassForAir = Class.forName(required("entity.class"), false, loader);
        if (MAPPING.getProperty("entity.getAirSupply") != null) {
            entityGetAirSupply = entityClassForAir.getMethod(required("entity.getAirSupply"));
        }
        if (MAPPING.getProperty("entity.getMaxAirSupply") != null) {
            entityGetMaxAirSupply = entityClassForAir.getMethod(required("entity.getMaxAirSupply"));
        }
        if (MAPPING.getProperty("player.foodData") != null && MAPPING.getProperty("fooddata.getFoodLevel") != null) {
            playerFoodDataField = fieldAny(playerClass2, required("player.foodData"));
            Class<?> foodClass = Class.forName(required("fooddata.class"), false, loader);
            foodDataGetFoodLevel = foodClass.getMethod(required("fooddata.getFoodLevel"));
            if (MAPPING.getProperty("fooddata.getSaturationLevel") != null) {
                foodDataGetSaturation = foodClass.getMethod(required("fooddata.getSaturationLevel"));
            }
        }
        if (MAPPING.getProperty("mobeffectinstance.getEffect") != null) {
            Class<?> effectInstanceClass = Class.forName(required("mobeffectinstance.class"), false, loader);
            mobEffectInstanceGetEffect = effectInstanceClass.getMethod(required("mobeffectinstance.getEffect"));
            mobEffectInstanceGetAmplifier = effectInstanceClass.getMethod(required("mobeffectinstance.getAmplifier"));
            if (MAPPING.getProperty("mobeffectinstance.getDuration") != null) {
                mobEffectInstanceGetDuration = effectInstanceClass.getMethod(required("mobeffectinstance.getDuration"));
            }
            if (MAPPING.getProperty("holder.value") != null) {
                Class<?> survivalHolderClass = Class.forName(required("holder.class"), false, loader);
                holderValue = survivalHolderClass.getMethod(required("holder.value"));
            }
            if (MAPPING.getProperty("builtinregistries.MOB_EFFECT") != null) {
                Class<?> builtinClass = Class.forName(required("builtinregistries.class"), false, loader);
                mobEffectRegistry = builtinClass.getField(required("builtinregistries.MOB_EFFECT")).get(null);
            }
        }
        Class<?> builtinClass2 = Class.forName(required("builtinregistries.class"), false, loader);
        itemRegistry = builtinClass2.getField(required("builtinregistries.ITEM")).get(null);
        blockRegistry = builtinClass2.getField(required("builtinregistries.BLOCK")).get(null);
        Class<?> registryClass2 = Class.forName(required("registry.class"), false, loader);
        registryGetKey = registryClass2.getMethod(required("registry.getKey"), Object.class);
        Class<?> mobEffectsClass = Class.forName(required("mobeffects.class"), false, loader);
        jumpEffectHolder = mobEffectsClass.getField(required("mobeffects.JUMP")).get(null);
        Class<?> effectInstanceClass = Class.forName(required("mobeffectinstance.class"), false, loader);
        getAmplifier = effectInstanceClass.getMethod(required("mobeffectinstance.getAmplifier"));
        Class<?> clientLevelClass = Class.forName(required("level.class"), false, loader);
        getChunkSource = clientLevelClass.getMethod(required("level.getChunkSource"));
        Class<?> chunkStatusClass = Class.forName(required("chunkstatus.class"), false, loader);
        chunkStatusFull = chunkStatusClass.getField(required("chunkstatus.FULL")).get(null);
        Class<?> chunkCacheClass = Class.forName(required("clientchunkcache.class"), false, loader);
        getChunk = chunkCacheClass.getMethod(required("clientchunkcache.getChunk"),
                int.class, int.class, chunkStatusClass, boolean.class);
        Class<?> blockPosClass = Class.forName(required("blockpos.class"), false, loader);
        Class<?> levelClass2 = Class.forName(required("level.class"), false, loader);
        getBlockState = levelClass2.getMethod(required("level.getBlockState"), blockPosClass);
        Class<?> blockStateClass = Class.forName(required("blockstate.class"), false, loader);
        blockStateGetBlock = blockStateClass.getMethod(required("blockstate.getBlock"));
        blockStateIsAir = blockStateClass.getMethod(required("blockstate.isAir"));
        Class<?> blockClass = Class.forName(required("block.class"), false, loader);
        blockGetFriction = blockClass.getMethod(required("block.getFriction"));
        Class<?> vec3iClass = Class.forName(required("vec3i.class"), false, loader);
        vec3iGetX = vec3iClass.getMethod(required("vec3i.getX"));
        vec3iGetY = vec3iClass.getMethod(required("vec3i.getY"));
        vec3iGetZ = vec3iClass.getMethod(required("vec3i.getZ"));
        Class<?> vecClass = Class.forName(required("vec3.class"), false, loader);
        vecX = publicField(vecClass, required("vec3.x"));
        vecY = publicField(vecClass, required("vec3.y"));
        vecZ = publicField(vecClass, required("vec3.z"));
        // Snapshot block position accessors before any packet hook can record a mutable BlockPos.
        tracker.resolveCoordinates(loader);
        resolved = true;
        log("MC_AI_AGENT_RESOLVED client=" + clientClass.getName() + " player=" + playerClass.getName()
                + " input=" + inputClass.getName());
    }

    private static Object screenOf(Object client) throws Exception {
        if (screenField != null) {
            return screenField.get(client);
        }
        Object gui = guiField.get(client);
        return gui == null ? null : guiScreen.invoke(gui);
    }

    private static Field publicField(Class<?> type, String name) throws NoSuchFieldException {
        Field field = type.getField(name);
        field.setAccessible(true);
        return field;
    }

    /** Public field first; fall back to a declared (possibly private) field for newer versions. */
    private static Field fieldAny(Class<?> type, String name) throws NoSuchFieldException {
        try {
            return publicField(type, name);
        } catch (NoSuchFieldException missing) {
            Field field = type.getDeclaredField(name);
            field.setAccessible(true);
            return field;
        }
    }

    private static String required(String key) {
        String value = MAPPING.getProperty(key);
        if (value == null || value.isBlank()) {
            throw new IllegalStateException("missing mapping key: " + key);
        }
        return value;
    }

    private static String fmt(double a, double b, double c) {
        return String.format(Locale.ROOT, "%.4f,%.4f,%.4f", a, b, c);
    }

    private static String fmt1(double value) {
        return String.format(Locale.ROOT, "%.2f", value);
    }

    private static void log(String message) {
        System.out.println(message);
        System.out.flush();
    }
}
