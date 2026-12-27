package io.mcai.bridge.agent;

import java.lang.instrument.Instrumentation;

/** Premain entry of the mc-ai Bridge agent (stage 3 experiment: tick hook, state read, input injection). */
public final class BridgeAgent {
    private BridgeAgent() {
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
                    "handleLevelChunkWithLight", "handleForgetLevelChunk", "handleAddEntity",
                    "handleRemoveEntities"}) {
                String name = BridgeHooks.mappingProperty("packetlistener." + handler);
                String desc = BridgeHooks.mappingProperty("packetlistener." + handler + ".desc");
                if (name != null && desc != null) {
                    String hook = switch (handler) {
                        case "handleBlockUpdate" -> "onBlockUpdatePacket";
                        case "handleChunkBlocksUpdate" -> "onChunkBlocksUpdatePacket";
                        case "handleLevelChunkWithLight" -> "onChunkLoadPacket";
                        case "handleAddEntity" -> "onAddEntityPacket";
                        case "handleRemoveEntities" -> "onRemoveEntitiesPacket";
                        default -> "onChunkUnloadPacket";
                    };
                    packetHooks.put(name + desc, hook);
                }
            }
            if (packetHooks.size() == 6) {
                instrumentation.addTransformer(new PacketHookTransformer(
                        BridgeHooks.mappingProperty("packetlistener.class"), packetHooks));
            } else {
                BridgeHooks.markHooksFailed();
            }
            String levelAdd = BridgeHooks.mappingProperty("level.addEntity");
            String levelAddDesc = BridgeHooks.mappingProperty("level.addEntity.desc");
            if (levelAdd != null && levelAddDesc != null) {
                instrumentation.addTransformer(new PacketHookTransformer(
                        BridgeHooks.mappingProperty("level.class"),
                        java.util.Map.of(levelAdd + levelAddDesc, "onLevelAddEntity")));
            }
            String gmAttack = BridgeHooks.mappingProperty("gamemode.attack");
            String gmAttackDesc = BridgeHooks.mappingProperty("gamemode.attack.desc");
            if (gmAttack != null && gmAttackDesc != null) {
                instrumentation.addTransformer(new PacketHookTransformer(
                        BridgeHooks.mappingProperty("gamemode.class"),
                        java.util.Map.of(gmAttack + gmAttackDesc, "onGameModeAttack")));
            }
            String setRemoved = BridgeHooks.mappingProperty("entity.setRemoved");
            String setRemovedDesc = BridgeHooks.mappingProperty("entity.setRemoved.desc");
            if (setRemoved != null && setRemovedDesc != null) {
                instrumentation.addTransformer(new PacketHookTransformer(
                        BridgeHooks.mappingProperty("entity.class"),
                        java.util.Map.of(setRemoved + setRemovedDesc, "onEntitySetRemoved")));
            }
            String lookupClass = BridgeHooks.mappingProperty("entitylookup.class");
            String lookupAdd = BridgeHooks.mappingProperty("entitylookup.add");
            String lookupRemove = BridgeHooks.mappingProperty("entitylookup.remove");
            String lookupDesc = BridgeHooks.mappingProperty("entitylookup.add.desc");
            if (lookupClass != null && lookupAdd != null && lookupRemove != null && lookupDesc != null) {
                java.util.Map<String, String> lookupHooks = new java.util.LinkedHashMap<>();
                lookupHooks.put(lookupAdd + lookupDesc, "onEntityLookupAdd");
                lookupHooks.put(lookupRemove + lookupDesc, "onEntityLookupRemove");
                instrumentation.addTransformer(new PacketHookTransformer(lookupClass, lookupHooks));
            }
            if (BridgeHooks.headless()) {
                instrumentation.addTransformer(new RenderSkipTransformer(BridgeHooks.targetClass(),
                        BridgeHooks.runTickMethod()));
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
