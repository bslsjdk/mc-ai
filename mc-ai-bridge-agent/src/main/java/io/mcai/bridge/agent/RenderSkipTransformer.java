package io.mcai.bridge.agent;

import org.objectweb.asm.ClassReader;
import org.objectweb.asm.ClassVisitor;
import org.objectweb.asm.ClassWriter;
import org.objectweb.asm.Label;
import org.objectweb.asm.MethodVisitor;
import org.objectweb.asm.Opcodes;

import java.lang.instrument.ClassFileTransformer;
import java.lang.instrument.IllegalClassFormatException;
import java.security.ProtectionDomain;

/**
 * Headless experiment: inside the mapped runTick(boolean) method, after the tick section and right
 * before the "Render" profiler section, ask {@link BridgeHooks#skipRender()} and return early when
 * enabled. Only registered when {@code -Dmcai.agent.headless=true}.
 */
public final class RenderSkipTransformer implements ClassFileTransformer {
    private final String targetClass;
    private final String runTickMethod;

    public RenderSkipTransformer(String targetClass, String runTickMethod) {
        this.targetClass = targetClass;
        this.runTickMethod = runTickMethod;
    }

    @Override
    public byte[] transform(Module module, ClassLoader loader, String className, Class<?> classBeingRedefined,
                            ProtectionDomain protectionDomain, byte[] classfileBuffer) throws IllegalClassFormatException {
        if (className == null || !className.equals(targetClass)) {
            return null;
        }
        try {
            ClassReader reader = new ClassReader(ClassVersionCompat.normalize(classfileBuffer));
            ClassWriter writer = new LoaderClassWriter(reader, ClassWriter.COMPUTE_FRAMES, loader);
            boolean[] injected = {false};
            ClassVisitor visitor = new ClassVisitor(Opcodes.ASM9, writer) {
                @Override
                public MethodVisitor visitMethod(int access, String name, String descriptor, String signature,
                                                 String[] exceptions) {
                    MethodVisitor next = super.visitMethod(access, name, descriptor, signature, exceptions);
                    if (name.equals(runTickMethod) && descriptor.equals("(Z)V")) {
                        return new MethodVisitor(Opcodes.ASM9, next) {
                            @Override
                            public void visitLdcInsn(Object value) {
                                if (!injected[0] && "Render".equals(value)) {
                                    injected[0] = true;
                                    super.visitMethodInsn(Opcodes.INVOKESTATIC,
                                            "io/mcai/bridge/agent/BridgeHooks", "skipRender", "()Z", false);
                                    Label cont = new Label();
                                    super.visitJumpInsn(Opcodes.IFEQ, cont);
                                    super.visitInsn(Opcodes.POP);
                                    super.visitInsn(Opcodes.RETURN);
                                    super.visitLabel(cont);
                                }
                                super.visitLdcInsn(value);
                            }
                        };
                    }
                    return next;
                }
            };
            reader.accept(visitor, ClassReader.EXPAND_FRAMES);
            if (!injected[0]) {
                System.out.println("MC_AI_AGENT_RENDER_SKIP_ERROR render marker not found in " + className);
                System.out.flush();
                return null;
            }
            System.out.println("MC_AI_AGENT_RENDER_SKIP_INSTALLED " + className.replace('/', '.') + "." + runTickMethod);
            System.out.flush();
            return writer.toByteArray();
        } catch (Throwable failure) {
            System.out.println("MC_AI_AGENT_RENDER_SKIP_ERROR " + failure);
            System.out.flush();
            return null;
        }
    }

    /** ClassWriter that resolves common supertypes with the class loader of the transformed class. */
    private static final class LoaderClassWriter extends ClassWriter {
        private final ClassLoader loader;

        LoaderClassWriter(ClassReader reader, int flags, ClassLoader loader) {
            super(reader, flags);
            this.loader = loader;
        }

        @Override
        protected String getCommonSuperClass(String type1, String type2) {
            try {
                Class<?> class1 = Class.forName(type1.replace('/', '.'), false, loader);
                Class<?> class2 = Class.forName(type2.replace('/', '.'), false, loader);
                if (class1.isAssignableFrom(class2)) {
                    return type1;
                }
                if (class2.isAssignableFrom(class1)) {
                    return type2;
                }
                if (class1.isInterface() || class2.isInterface()) {
                    return "java/lang/Object";
                }
                Class<?> current = class1;
                do {
                    current = current.getSuperclass();
                } while (current != null && !current.isAssignableFrom(class2));
                return current == null ? "java/lang/Object" : current.getName().replace('.', '/');
            } catch (Throwable failure) {
                return "java/lang/Object";
            }
        }
    }
}
