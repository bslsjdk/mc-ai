package io.mcai.bridge.agent;

import org.junit.jupiter.api.Test;

import java.lang.reflect.Method;

import static org.junit.jupiter.api.Assertions.assertEquals;
import static org.junit.jupiter.api.Assertions.assertNotNull;
import static org.junit.jupiter.api.Assertions.assertNull;

class EntitySamplerResolutionTest {
    static final class Data {
        public boolean get(String accessor) { return true; }
        public String other(String value) { return value; }
    }

    @Test
    void resolvesSingleArgMethodRegardlessOfParameterType() {
        Method method = EntitySampler.resolveSingleArgMethod(Data.class, "get");
        assertNotNull(method);
        assertEquals(1, method.getParameterCount());
        assertEquals(String.class, method.getParameterTypes()[0]);
    }

    @Test
    void missingMethodReturnsNullInsteadOfThrowing() {
        assertNull(EntitySampler.resolveSingleArgMethod(Data.class, "missing"));
    }
}
