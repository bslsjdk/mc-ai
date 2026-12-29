package io.mcai.bridge.agent;

import org.objectweb.asm.ClassReader;
import org.objectweb.asm.ClassVisitor;
import org.objectweb.asm.ClassWriter;
import org.objectweb.asm.MethodVisitor;
import org.objectweb.asm.Opcodes;

import java.lang.instrument.ClassFileTransformer;
import java.lang.instrument.IllegalClassFormatException;
import java.security.ProtectionDomain;

/**
 * Headless audio experiment: replace a mapped private/void no-arg method (1.21.1
 * {@code SoundEngine.loadLibrary()}) with an immediate RETURN. The client still constructs the
 * SoundEngine/SoundManager, but OpenAL device/context init is never attempted; sound engine
 * stays unloaded (the client already handles that state on audio init failure). Only registered
 * when {@code -Dmcai.agent.headless=true} and the mapping provides the keys.
 */
public final class MethodSkipTransformer implements ClassFileTransformer {
    private final String targetClass;
    private final String targetMethod;
    private final String installedLabel;

    public MethodSkipTransformer(String targetClass, String targetMethod) {
        this(targetClass, targetMethod, "MC_AI_AGENT_SOUND_SKIP_INSTALLED");
    }

    public MethodSkipTransformer(String targetClass, String targetMethod, String installedLabel) {
        this.targetClass = targetClass;
        this.targetMethod = targetMethod;
        this.installedLabel = installedLabel;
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
            boolean[] replaced = {false};
            ClassVisitor visitor = new ClassVisitor(Opcodes.ASM9, writer) {
                @Override
                public MethodVisitor visitMethod(int access, String name, String descriptor, String signature,
                                                 String[] exceptions) {
                    if (name.equals(targetMethod) && descriptor.equals("()V")) {
                        replaced[0] = true;
                        MethodVisitor mv = super.visitMethod(access, name, descriptor, signature, exceptions);
                        mv.visitCode();
                        mv.visitInsn(Opcodes.RETURN);
                        mv.visitMaxs(0, 0);
                        mv.visitEnd();
                        return null;
                    }
                    return super.visitMethod(access, name, descriptor, signature, exceptions);
                }
            };
            reader.accept(visitor, 0);
            if (!replaced[0]) {
                System.out.println("MC_AI_AGENT_METHOD_SKIP_ERROR method not found " + className + "." + targetMethod);
                System.out.flush();
                return null;
            }
            System.out.println(installedLabel + " " + className.replace('/', '.') + "." + targetMethod);
            System.out.flush();
            return writer.toByteArray();
        } catch (Throwable failure) {
            System.out.println("MC_AI_AGENT_METHOD_SKIP_ERROR " + failure);
            System.out.flush();
            return null;
        }
    }
}
