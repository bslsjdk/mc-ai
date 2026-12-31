package io.mcai.bridge.agent;

import org.objectweb.asm.ClassReader;
import org.objectweb.asm.ClassVisitor;
import org.objectweb.asm.ClassWriter;
import org.objectweb.asm.MethodVisitor;
import org.objectweb.asm.Opcodes;

import java.lang.instrument.ClassFileTransformer;
import java.lang.instrument.IllegalClassFormatException;
import java.security.ProtectionDomain;
import java.util.Map;

/** Inserts BridgeHooks.on*Packet(packet) calls at the entry of mapped packet-handler methods. */
public final class PacketHookTransformer implements ClassFileTransformer {
    private final String targetClass;
    private final Map<String, String> hooksByMethodKey;
    private final boolean atEntry;

    public PacketHookTransformer(String targetClass, Map<String, String> hooksByMethodKey) {
        this(targetClass, hooksByMethodKey, false);
    }

    public PacketHookTransformer(String targetClass, Map<String, String> hooksByMethodKey, boolean atEntry) {
        // ClassFileTransformer receives JVM internal names (a/b/C), while identity mappings
        // (26.3) store dotted names; normalize so both mapped and identity properties match.
        this.targetClass = targetClass == null ? null : targetClass.replace('.', '/');
        // Identity mappings (26.3) produce dotted descriptors; JVM descriptors use slashes.
        java.util.Map<String, String> normalized = new java.util.LinkedHashMap<>();
        if (hooksByMethodKey != null) {
            for (Map.Entry<String, String> entry : hooksByMethodKey.entrySet()) {
                normalized.put(entry.getKey().replace('.', '/'), entry.getValue());
            }
        }
        this.hooksByMethodKey = normalized;
        this.atEntry = atEntry;
    }

    @Override
    public byte[] transform(Module module, ClassLoader loader, String className, Class<?> classBeingRedefined,
                            ProtectionDomain protectionDomain, byte[] classfileBuffer) throws IllegalClassFormatException {
        if (className != null && className.endsWith("ClientPacketListener")
                && !className.equals(targetClass)) {
            System.out.println("MC_AI_AGENT_PACKET_TARGET_MISMATCH actual=" + className
                    + " target=" + targetClass);
            System.out.flush();
        }
        if (className == null || !className.equals(targetClass)) {
            return null;
        }
        try {
            ClassReader reader = new ClassReader(ClassVersionCompat.normalize(classfileBuffer));
            ClassWriter writer = new ClassWriter(reader, ClassWriter.COMPUTE_MAXS);
            int[] installed = {0};
            ClassVisitor visitor = new ClassVisitor(Opcodes.ASM9, writer) {
                @Override
                public MethodVisitor visitMethod(int access, String name, String descriptor, String signature,
                                                 String[] exceptions) {
                    MethodVisitor next = super.visitMethod(access, name, descriptor, signature, exceptions);
                    String hook = hooksByMethodKey.get(name + descriptor);
                    if (hook == null) {
                        return next;
                    }
                    installed[0]++;
                    if (atEntry) {
                        return new MethodVisitor(Opcodes.ASM9, next) {
                            // Entry hooks avoid injecting before RETURN sites whose stack map says
                            // local 1 is already Top (1.21.1 handleAddEntity caused VerifyError).
                            @Override
                            public void visitCode() {
                                super.visitCode();
                                next.visitVarInsn(Opcodes.ALOAD, 1);
                                next.visitMethodInsn(Opcodes.INVOKESTATIC, "io/mcai/bridge/agent/BridgeHooks",
                                        hook, "(Ljava/lang/Object;)V", false);
                            }
                        };
                    }
                    return new MethodVisitor(Opcodes.ASM9, next) {
                        // Hook at handler exit (after the packet's state is applied): recording at
                        // entry races with the next client tick flush, which could read the old
                        // BlockState and emit a block_delta with the stale stateId (delta-probe
                        // stateMatches=false flake).
                        @Override
                        public void visitInsn(int opcode) {
                            if (opcode == Opcodes.RETURN) {
                                next.visitVarInsn(Opcodes.ALOAD, 1);
                                next.visitMethodInsn(Opcodes.INVOKESTATIC, "io/mcai/bridge/agent/BridgeHooks",
                                        hook, "(Ljava/lang/Object;)V", false);
                            }
                            super.visitInsn(opcode);
                        }
                    };
                }
            };
            reader.accept(visitor, 0);
            System.out.println("MC_AI_AGENT_PACKET_HOOKS_INSTALLED " + className.replace('/', '.')
                    + " count=" + installed[0]);
            System.out.flush();
            return writer.toByteArray();
        } catch (Throwable failure) {
            BridgeHooks.markHooksFailed();
            System.out.println("MC_AI_AGENT_PACKET_HOOK_ERROR " + failure);
            System.out.flush();
            return null;
        }
    }
}
