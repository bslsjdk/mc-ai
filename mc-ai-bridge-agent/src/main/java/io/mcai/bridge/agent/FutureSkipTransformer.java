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
 * Opt-in headless resource experiment: replace a mapped method returning CompletableFuture with
 * an immediate {@code CompletableFuture.completedFuture(Collections.emptyMap())}, skipping the
 * real asset work while keeping the async reload chain resolvable. Default off; only installed when
 * the caller explicitly enables the experiment and the mapping provides the target.
 */
public final class FutureSkipTransformer implements ClassFileTransformer {
    private final String targetClass;
    private final String targetMethod;
    private final String installedLabel;
    private final boolean nullResult;

    public FutureSkipTransformer(String targetClass, String targetMethod, String installedLabel) {
        this(targetClass, targetMethod, installedLabel, false);
    }

    public FutureSkipTransformer(String targetClass, String targetMethod, String installedLabel,
                                 boolean nullResult) {
        this.targetClass = targetClass;
        this.targetMethod = targetMethod;
        this.installedLabel = installedLabel;
        this.nullResult = nullResult;
    }

    @Override
    public byte[] transform(Module module, ClassLoader loader, String className, Class<?> classBeingRedefined,
                            ProtectionDomain protectionDomain, byte[] classfileBuffer) throws IllegalClassFormatException {
        if (className == null || !className.equals(targetClass)) return null;
        try {
            ClassReader reader = new ClassReader(ClassVersionCompat.normalize(classfileBuffer));
            ClassWriter writer = new ClassWriter(reader, ClassWriter.COMPUTE_MAXS);
            boolean[] replaced = {false};
            ClassVisitor visitor = new ClassVisitor(Opcodes.ASM9, writer) {
                @Override
                public MethodVisitor visitMethod(int access, String name, String descriptor, String signature,
                                                 String[] exceptions) {
                    if (name.equals(targetMethod)
                            && descriptor.endsWith(")Ljava/util/concurrent/CompletableFuture;")) {
                        replaced[0] = true;
                        MethodVisitor mv = super.visitMethod(access, name, descriptor, signature, exceptions);
                        mv.visitCode();
                        if (nullResult) {
                            mv.visitInsn(Opcodes.ACONST_NULL);
                        } else {
                            mv.visitMethodInsn(Opcodes.INVOKESTATIC, "java/util/Collections",
                                    "emptyMap", "()Ljava/util/Map;", false);
                        }
                        mv.visitMethodInsn(Opcodes.INVOKESTATIC, "java/util/concurrent/CompletableFuture",
                                "completedFuture", "(Ljava/lang/Object;)Ljava/util/concurrent/CompletableFuture;", false);
                        mv.visitInsn(Opcodes.ARETURN);
                        mv.visitMaxs(0, 0);
                        mv.visitEnd();
                        return null;
                    }
                    return super.visitMethod(access, name, descriptor, signature, exceptions);
                }
            };
            reader.accept(visitor, 0);
            if (!replaced[0]) {
                System.out.println("MC_AI_AGENT_FUTURE_SKIP_ERROR method not found " + className + "." + targetMethod);
                System.out.flush();
                return null;
            }
            System.out.println(installedLabel + " " + className.replace('/', '.') + "." + targetMethod);
            System.out.flush();
            return writer.toByteArray();
        } catch (Throwable failure) {
            System.out.println("MC_AI_AGENT_FUTURE_SKIP_ERROR " + failure);
            System.out.flush();
            return null;
        }
    }
}
