package io.mcai.bridge.agent;

import org.objectweb.asm.ClassReader;
import org.objectweb.asm.ClassVisitor;
import org.objectweb.asm.ClassWriter;
import org.objectweb.asm.MethodVisitor;
import org.objectweb.asm.Opcodes;

import java.lang.instrument.ClassFileTransformer;
import java.lang.instrument.IllegalClassFormatException;
import java.security.ProtectionDomain;

/** Inserts a call to {@link BridgeHooks#onClientTick(Object)} at the start of the mapped client tick method. */
public final class MinecraftTickTransformer implements ClassFileTransformer {
    private final String targetClass;
    private final String targetMethod;

    public MinecraftTickTransformer(String targetClass, String targetMethod) {
        this.targetClass = targetClass;
        this.targetMethod = targetMethod;
    }

    @Override
    public byte[] transform(Module module, ClassLoader loader, String className, Class<?> classBeingRedefined,
                            ProtectionDomain protectionDomain, byte[] classfileBuffer) throws IllegalClassFormatException {
        if (className == null || !className.equals(targetClass)) {
            return null;
        }
        try {
            ClassReader reader = new ClassReader(ClassVersionCompat.normalize(classfileBuffer));
            ClassWriter writer = new ClassWriter(reader, ClassWriter.COMPUTE_MAXS);
            ClassVisitor visitor = new ClassVisitor(Opcodes.ASM9, writer) {
                @Override
                public MethodVisitor visitMethod(int access, String name, String descriptor, String signature,
                                                 String[] exceptions) {
                    MethodVisitor next = super.visitMethod(access, name, descriptor, signature, exceptions);
                    if (name.equals(targetMethod) && descriptor.equals("()V")) {
                        return new MethodVisitor(Opcodes.ASM9, next) {
                            @Override
                            public void visitCode() {
                                super.visitCode();
                                next.visitVarInsn(Opcodes.ALOAD, 0);
                                next.visitMethodInsn(Opcodes.INVOKESTATIC, "io/mcai/bridge/agent/BridgeHooks",
                                        "onClientTick", "(Ljava/lang/Object;)V", false);
                            }
                        };
                    }
                    return next;
                }
            };
            reader.accept(visitor, 0);
            System.out.println("MC_AI_AGENT_TRANSFORMED " + className.replace('/', '.') + "." + targetMethod);
            System.out.flush();
            return writer.toByteArray();
        } catch (Throwable failure) {
            System.out.println("MC_AI_AGENT_TRANSFORM_ERROR " + failure);
            System.out.flush();
            return null;
        }
    }
}
