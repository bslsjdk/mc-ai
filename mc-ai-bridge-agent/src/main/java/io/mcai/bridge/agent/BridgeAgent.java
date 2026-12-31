package io.mcai.bridge.agent;

import java.lang.instrument.Instrumentation;

/** Premain entry of the mc-ai Bridge agent (stage 3 experiment: tick hook, state read, input injection). */
public final class BridgeAgent {
    private BridgeAgent() {
    }

    private static void addVisualSkip(Instrumentation instrumentation, String classKey, String methodKey) {
        String cls = BridgeHooks.mappingProperty(classKey + ".class");
        String method = BridgeHooks.mappingProperty(classKey + "." + methodKey);
        if (cls == null || cls.isBlank() || method == null || method.isBlank()) {
            System.out.println("MC_AI_AGENT_VISUAL_SKIP_ABSENT " + classKey + "." + methodKey);
            System.out.flush();
            return;
        }
        instrumentation.addTransformer(new MethodSkipTransformer(cls.replace('.', '/'), method,
                "MC_AI_AGENT_VISUAL_SKIP_INSTALLED"));
    }

    public static void premain(String agentArgs, Instrumentation instrumentation) {
        String mappingPath = System.getProperty("mcai.agent.mapping", "");
        if (mappingPath.isEmpty()) {
            System.out.println("MC_AI_AGENT_PREMAIN_ERROR missing -Dmcai.agent.mapping");
            System.out.flush();
            return;
        }
        try {
            BridgeHooks.init(mappingPath);
            instrumentation.addTransformer(new MinecraftTickTransformer(BridgeHooks.targetClass(),
                    BridgeHooks.targetMethod()));
            java.util.Map<String, String> packetHooks = new java.util.LinkedHashMap<>();
            for (String handler : new String[]{"handleBlockUpdate", "handleChunkBlocksUpdate",
                    "handleLevelChunkWithLight", "handleForgetLevelChunk"}) {
                String name = BridgeHooks.mappingProperty("packetlistener." + handler);
                String desc = BridgeHooks.mappingProperty("packetlistener." + handler + ".desc");
                if (name != null && desc != null) {
                    String hook = switch (handler) {
                        case "handleBlockUpdate" -> "onBlockUpdatePacket";
                        case "handleChunkBlocksUpdate" -> "onChunkBlocksUpdatePacket";
                        case "handleLevelChunkWithLight" -> "onChunkLoadPacket";
                        default -> "onChunkUnloadPacket";
                    };
                    packetHooks.put(name + desc.replace('.', '/'), hook);
                }
            }
            String packetTarget = BridgeHooks.mappingProperty("packetlistener.class");
            System.out.println("MC_AI_AGENT_PACKET_SETUP target=" + packetTarget + " hooks=" + packetHooks.keySet());
            System.out.flush();
            if (packetHooks.size() == 4 && packetTarget != null && !packetTarget.isBlank()) {
                instrumentation.addTransformer(new PacketHookTransformer(packetTarget.replace('.', '/'), packetHooks));
                System.out.println("MC_AI_AGENT_PACKET_TRANSFORMER_ADDED " + packetTarget);
                System.out.flush();
                String addHook = BridgeHooks.mappingProperty("packetlistener.handleAddEntity");
                String addDesc = BridgeHooks.mappingProperty("packetlistener.handleAddEntity.desc");
                boolean debugEntityPackets = Boolean.parseBoolean(System.getProperty("mcai.agent.debugEntityPackets",
                        System.getenv().getOrDefault("MCAI_AGENT_DEBUG_ENTITY_PACKETS", "false")));
                System.out.println("MC_AI_AGENT_ADD_ENTITY_PACKET_HOOK_CONFIG enabled=" + debugEntityPackets);
                System.out.flush();
                if (debugEntityPackets && addHook != null && addDesc != null) {
                    java.util.Map<String, String> extra = new java.util.LinkedHashMap<>();
                    extra.put(addHook + addDesc.replace('.', '/'), "onAddEntityPacket");
                    String remHook = BridgeHooks.mappingProperty("packetlistener.handleRemoveEntities");
                    String remDesc = BridgeHooks.mappingProperty("packetlistener.handleRemoveEntities.desc");
                    if (remHook != null && remDesc != null) {
                        extra.put(remHook + remDesc.replace('.', '/'), "onRemoveEntitiesPacket");
                    }
                    instrumentation.addTransformer(new PacketHookTransformer(packetTarget.replace('.', '/'), extra, true));
                    System.out.println("MC_AI_AGENT_ADD_ENTITY_PACKET_HOOK_ADDED " + extra.keySet());
                    System.out.flush();
                }
            } else {
                System.out.println("MC_AI_AGENT_PACKET_TRANSFORMER_SKIPPED hooks=" + packetHooks.size()
                        + " target=" + packetTarget + " missing=" + java.util.Arrays.stream(
                        new String[]{"handleBlockUpdate", "handleChunkBlocksUpdate",
                                "handleLevelChunkWithLight", "handleForgetLevelChunk"})
                        .filter(h -> BridgeHooks.mappingProperty("packetlistener." + h) == null
                                || BridgeHooks.mappingProperty("packetlistener." + h + ".desc") == null)
                        .toList());
                System.out.flush();
                BridgeHooks.markHooksFailed();
            }
            if (BridgeHooks.headless()) {
                instrumentation.addTransformer(new RenderSkipTransformer(BridgeHooks.targetClass(),
                        BridgeHooks.runTickMethod()));
                String soundClass = BridgeHooks.mappingProperty("soundengine.class");
                String soundLoad = BridgeHooks.mappingProperty("soundengine.loadLibrary");
                if (soundClass != null && !soundClass.isBlank() && soundLoad != null && !soundLoad.isBlank()) {
                    instrumentation.addTransformer(new MethodSkipTransformer(
                            soundClass.replace('.', '/'), soundLoad));
                } else {
                    System.out.println("MC_AI_AGENT_SOUND_SKIP_SKIPPED mapping keys absent");
                    System.out.flush();
                }
                boolean visualSkip = Boolean.parseBoolean(System.getProperty("mcai.agent.visualSkip", "true"));
                System.out.println("MC_AI_AGENT_VISUAL_SKIP_CONFIG enabled=" + visualSkip);
                System.out.flush();
                if (visualSkip) {
                    // LevelRenderer allChanged/tick are opt-in only: CI showed skipping them
                    // leaves the 1.21.1 client stuck before world join (player=null).
                    boolean legacyLevelRenderer = Boolean.parseBoolean(
                            System.getProperty("mcai.agent.visualSkip.levelRenderer", "false"));
                    boolean levelRendererTick = legacyLevelRenderer || Boolean.parseBoolean(
                            System.getProperty("mcai.agent.visualSkip.levelRendererTick", "false"));
                    boolean levelRendererAllChanged = legacyLevelRenderer || Boolean.parseBoolean(
                            System.getProperty("mcai.agent.visualSkip.levelRendererAllChanged", "false"));
                    System.out.println("MC_AI_AGENT_VISUAL_SKIP_LEVEL_RENDERER tick=" + levelRendererTick
                            + " allChanged=" + levelRendererAllChanged);
                    System.out.flush();
                    if (levelRendererAllChanged) {
                        addVisualSkip(instrumentation, "levelrenderer", "allChanged");
                    }
                    if (levelRendererTick) {
                        addVisualSkip(instrumentation, "levelrenderer", "tick");
                    }
                    addVisualSkip(instrumentation, "particleengine", "tick");
                }
                boolean resourceSkip = Boolean.parseBoolean(System.getProperty(
                        "mcai.agent.resourceSkip.modelBlockModels",
                        System.getenv().getOrDefault("MCAI_AGENT_RESOURCE_SKIP_MODEL_BLOCKMODELS", "false")));
                boolean textureSkip = Boolean.parseBoolean(System.getProperty(
                        "mcai.agent.resourceSkip.textures",
                        System.getenv().getOrDefault("MCAI_AGENT_RESOURCE_SKIP_TEXTURES", "false")));
                System.out.println("MC_AI_AGENT_RESOURCE_SKIP_CONFIG modelBlockModels=" + resourceSkip
                        + " textures=" + textureSkip);
                System.out.flush();
                if (resourceSkip) {
                    String modelManagerClass = BridgeHooks.mappingProperty("modelmanager.class");
                    String loadBlockModels = BridgeHooks.mappingProperty("modelmanager.loadBlockModels");
                    if (modelManagerClass != null && !modelManagerClass.isBlank()
                            && loadBlockModels != null && !loadBlockModels.isBlank()) {
                        instrumentation.addTransformer(new FutureSkipTransformer(
                                modelManagerClass.replace('.', '/'), loadBlockModels,
                                "MC_AI_AGENT_FUTURE_SKIP_INSTALLED"));
                    } else {
                        System.out.println("MC_AI_AGENT_RESOURCE_SKIP_SKIPPED mapping keys absent");
                        System.out.flush();
                    }
                }
                if (textureSkip) {
                    String textureManagerClass = BridgeHooks.mappingProperty("texturemanager.class");
                    String textureReload = BridgeHooks.mappingProperty("texturemanager.reload");
                    if (textureManagerClass != null && !textureManagerClass.isBlank()
                            && textureReload != null && !textureReload.isBlank()) {
                        instrumentation.addTransformer(new FutureSkipTransformer(
                                textureManagerClass.replace('.', '/'), textureReload,
                                "MC_AI_AGENT_FUTURE_SKIP_TEXTURES_INSTALLED", true));
                    } else {
                        System.out.println("MC_AI_AGENT_RESOURCE_SKIP_TEXTURES_SKIPPED mapping keys absent");
                        System.out.flush();
                    }
                }
            }
            System.out.println("MC_AI_AGENT_PREMAIN target=" + BridgeHooks.targetClass() + "."
                    + BridgeHooks.targetMethod() + " mapping=" + mappingPath);
            System.out.flush();
            String endpointFile = System.getProperty("mcai.agent.endpointFile", "");
            if (!endpointFile.isEmpty()) {
                BridgeServer server = BridgeServer.start(java.nio.file.Path.of(endpointFile));
                BridgeHooks.attachServer(server);
                System.out.println("MC_AI_AGENT_IPC_LISTENING port=" + server.port());
                System.out.flush();
            }
        } catch (Throwable failure) {
            System.out.println("MC_AI_AGENT_PREMAIN_ERROR " + failure);
            System.out.flush();
        }
    }
}
