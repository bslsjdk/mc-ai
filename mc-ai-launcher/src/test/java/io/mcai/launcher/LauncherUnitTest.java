package io.mcai.launcher;

import io.mcai.version.VersionDescriptor;
import com.google.gson.JsonArray;
import com.google.gson.JsonParser;
import org.junit.jupiter.api.Test;
import org.junit.jupiter.api.io.TempDir;

import java.nio.file.Files;
import java.nio.file.Path;
import java.util.List;
import java.util.Map;

import static org.junit.jupiter.api.Assertions.assertEquals;
import static org.junit.jupiter.api.Assertions.assertFalse;
import static org.junit.jupiter.api.Assertions.assertNotNull;
import static org.junit.jupiter.api.Assertions.assertNull;
import static org.junit.jupiter.api.Assertions.assertTrue;

class LauncherUnitTest {
    private static final String VERSION_JSON = """
            {
              "id": "1.21.1", "type": "release", "mainClass": "net.minecraft.client.main.Main",
              "assets": "17",
              "assetIndex": {"id":"17","sha1":"aa","size":10,"url":"https://example.invalid/17.json"},
              "downloads": {
                "client": {"sha1":"bb","size":20,"url":"https://example.invalid/client.jar"},
                "server": {"sha1":"cc","size":30,"url":"https://example.invalid/server.jar"}
              },
              "javaVersion": {"majorVersion": 21},
              "libraries": [
                {"name":"a:b:1","downloads":{"artifact":{"path":"a/b/1/b-1.jar","sha1":"dd","size":5,"url":"https://example.invalid/b.jar"}}},
                {"name":"mac:only:1","downloads":{"artifact":{"path":"mac/only.jar","sha1":"ee","size":5,"url":"https://example.invalid/m.jar"}},
                 "rules":[{"action":"allow","os":{"name":"osx"}}]}
              ],
              "arguments": {
                "jvm": ["-Djava.library.path=${natives_directory}", "-cp", "${classpath}"],
                "game": ["--username", "${auth_player_name}", "--version", "${version_name}",
                         "--gameDir", "${game_directory}", "--assetsDir", "${assets_root}",
                         "--assetIndex", "${assets_index_name}", "--uuid", "${auth_uuid}",
                         "--accessToken", "${auth_access_token}", "--userType", "${user_type}"]
              },
              "logging": {"client": {"argument":"-Dlog4j.configurationFile=${path}",
                "file": {"id":"client-1.12.xml","sha1":"ff","size":40,"url":"https://example.invalid/log.xml"}}}
            }
            """;

    @Test
    void parsesVersionJson() {
        VersionJson version = VersionJson.parse(VERSION_JSON);
        assertEquals("1.21.1", version.id());
        assertEquals("net.minecraft.client.main.Main", version.mainClass());
        assertEquals(21, version.javaMajor());
        assertEquals(2, version.libraries().size());
        assertEquals("a/b/1/b-1.jar", version.libraries().get(0).artifact().path());
        assertEquals(3, version.jvmArgs().size());
        assertNotNull(version.logging());
        assertEquals("client-1.12.xml", version.logging().id());
        assertEquals("bb", version.downloads().get("client").sha1());
    }

    @Test
    void evaluatesRules() {
        JsonArray allowLinux = JsonParser.parseString("[{\"action\":\"allow\",\"os\":{\"name\":\"linux\"}}]").getAsJsonArray();
        assertTrue(Rules.allowed(allowLinux, new Platform("linux", "x86_64"), Map.of()));
        assertFalse(Rules.allowed(allowLinux, new Platform("windows", "x86_64"), Map.of()));
        JsonArray disallowOsx = JsonParser.parseString(
                "[{\"action\":\"allow\"},{\"action\":\"disallow\",\"os\":{\"name\":\"osx\"}}]").getAsJsonArray();
        assertFalse(Rules.allowed(disallowOsx, new Platform("osx", "arm64"), Map.of()));
        assertTrue(Rules.allowed(disallowOsx, new Platform("linux", "arm64"), Map.of()));
        JsonArray feature = JsonParser.parseString(
                "[{\"action\":\"allow\",\"features\":{\"has_custom_resolution\":true}}]").getAsJsonArray();
        assertFalse(Rules.allowed(feature, new Platform("linux", "x86_64"), Map.of()));
        assertTrue(Rules.allowed(feature, new Platform("linux", "x86_64"), Map.of("has_custom_resolution", true)));
    }

    @Test
    void parsesJavaVersion() {
        assertEquals(21, JavaRuntime.parseMajor("openjdk version \"21.0.13\" 2025-10-21"));
        assertEquals(17, JavaRuntime.parseMajor("java version \"17.0.9\" 2023-10-17"));
        assertEquals(8, JavaRuntime.parseMajor("java version \"1.8.0_392\""));
        assertEquals(-1, JavaRuntime.parseMajor("garbage"));
    }

    @Test
    void buildsCommandLineWithPlaceholders(@TempDir Path temp) throws Exception {
        VersionJson version = VersionJson.parse(VERSION_JSON);
        Path root = temp.resolve("root");
        Path gameDir = temp.resolve("game");
        Path natives = temp.resolve("natives");
        Path logConfig = temp.resolve("client-1.12.xml");
        Files.createDirectories(root.resolve("libraries/a/b/1"));
        Files.writeString(root.resolve("libraries/a/b/1/b-1.jar"), "x");
        Files.createDirectories(root.resolve("versions/1.21.1"));
        Files.writeString(root.resolve("versions/1.21.1/1.21.1.jar"), "x");
        JavaInfo java = new JavaInfo(Path.of("/opt/java/bin/java"), 21, "openjdk", false);
        CommandBuilder.LaunchContext context = new CommandBuilder.LaunchContext(java, root, "1.21.1", version,
                gameDir, root.resolve("assets"), natives, logConfig, Account.offline("Tester"), 512,
                List.of("-XX:+UseG1GC"), List.of("--quickPlaySingleplayer", "world"), true);
        List<String> command = CommandBuilder.build(context);
        assertEquals("/opt/java/bin/java", command.get(0));
        assertTrue(command.contains("-Djava.library.path=" + natives.toAbsolutePath()));
        assertTrue(command.contains("-Dlog4j.configurationFile=" + logConfig.toAbsolutePath()));
        assertTrue(command.contains("-Xmx512m"));
        assertTrue(command.contains("-XX:+UseG1GC"));
        assertTrue(command.contains("-Dmcai.agent.headless=true"));
        int main = command.indexOf("net.minecraft.client.main.Main");
        assertTrue(main > 0);
        assertEquals("--username", command.get(main + 1));
        assertEquals("Tester", command.get(main + 2));
        assertEquals("--accessToken", command.get(command.indexOf("--accessToken")));
        assertEquals("0", command.get(command.indexOf("--accessToken") + 1));
        assertEquals("legacy", command.get(command.indexOf("--userType") + 1));
        assertEquals("--quickPlaySingleplayer", command.get(command.size() - 2));
        assertFalse(command.contains("mac/only.jar"), "osx-only library must not be on a non-osx classpath");
        String cp = command.get(command.indexOf("-cp") + 1);
        assertTrue(cp.contains("b-1.jar"));
        assertTrue(cp.contains("1.21.1.jar"));
    }

    @Test
    void offlineAccountHasStableUuid() {
        Account account = Account.offline("Tester");
        assertEquals("Tester", account.username());
        assertEquals("0", account.accessToken());
        assertEquals("legacy", account.userType());
        assertEquals(account.uuid(), Account.offline("Tester").uuid());
        assertEquals(36, account.uuid().length());
    }

    @Test
    void profilesAndServersPersist(@TempDir Path temp) throws Exception {
        ProfileStore store = new ProfileStore(temp);
        store.saveProfile(new ProfileStore.Profile("main", "1.21.1", temp.resolve("game"), null, 512,
                List.of("-XX:+UseG1GC"), "127.0.0.1:25565"));
        store.addServer("local", "127.0.0.1", 25565);
        ProfileStore reopened = new ProfileStore(temp);
        List<ProfileStore.Profile> profiles = reopened.profiles();
        assertEquals(1, profiles.size());
        assertEquals("main", profiles.get(0).name());
        assertEquals(512, profiles.get(0).memoryMb());
        assertEquals("127.0.0.1:25565", profiles.get(0).server());
        assertEquals(1, reopened.servers().size());
        assertEquals("127.0.0.1", reopened.servers().get(0).host());
    }

    @Test
    void tailsLogsAndDetectsCrashes(@TempDir Path temp) throws Exception {
        Path log = temp.resolve("client.log");
        StringBuilder text = new StringBuilder();
        for (int i = 0; i < 200; i++) {
            text.append("line ").append(i).append('\n');
        }
        Files.writeString(log, text.toString());
        List<String> tail = LogTail.tail(log, 3);
        assertEquals(List.of("line 197", "line 198", "line 199"), tail);
        assertNull(CrashDetector.detect(log, 0));
        assertEquals("non-zero exit code: 1", CrashDetector.detect(log, 1));
        Files.writeString(log, "hello\n---- Minecraft Crash Report ----\n");
        assertEquals("crash marker: ---- Minecraft Crash Report ----", CrashDetector.detect(log, 0));
    }

    @Test
    void parsesAssetIndex() {
        AssetIndex index = AssetIndex.parse("{\"objects\":{\"sounds/a.ogg\":{\"hash\":\"" + "a".repeat(40)
                + "\",\"size\":12}}}");
        assertEquals(1, index.objects().size());
        assertEquals(12, index.objects().get("sounds/a.ogg").size());
    }

    @Test
    void manifestFindsVersion() {
        VersionManifest manifest = VersionManifest.parse("""
                {"latest":{"release":"1.21.1","snapshot":"1.21.2-pre1"},
                 "versions":[{"id":"1.21.1","type":"release","url":"https://example.invalid/1.21.1.json","sha1":"ab","releaseTime":"2024-08-08"}]}
                """);
        assertEquals("1.21.1", manifest.latest().release());
        assertNotNull(manifest.find("1.21.1"));
        assertNull(manifest.find("9.9.9"));
    }
    @Test
    void assetPolicySkipsOptionalAssetsByDefault(@TempDir Path temp) throws Exception {
        assertTrue(AssetPolicy.MINIMAL.keep("minecraft/textures/block/stone.png"));
        assertTrue(AssetPolicy.MINIMAL.keep("minecraft/font/default.json"));
        assertTrue(AssetPolicy.MINIMAL.keep("minecraft/sounds.json"));
        assertTrue(AssetPolicy.MINIMAL.keep("icons/icon_128x128.png"));
        assertTrue(AssetPolicy.MINIMAL.keep("minecraft/lang/en_gb.json"));
        assertFalse(AssetPolicy.MINIMAL.keep("minecraft/sounds/music/menu/menu1.ogg"));
        assertFalse(AssetPolicy.MINIMAL.keep("minecraft/lang/de_de.json"));
        assertFalse(AssetPolicy.NO_AUDIO.keep("minecraft/sounds/music/menu/menu1.ogg"));
        assertTrue(AssetPolicy.NO_AUDIO.keep("minecraft/lang/de_de.json"));
        assertTrue(AssetPolicy.FULL.keep("minecraft/sounds/music/menu/menu1.ogg"));
        assertEquals(AssetPolicy.MINIMAL, AssetPolicy.parse(null));
        assertEquals(AssetPolicy.FULL, AssetPolicy.parse("full"));
    }

    @Test
    void assetPolicyFiltersIndexAndAccountsBytes(@TempDir Path temp) throws Exception {
        String hash = "a".repeat(40);
        String hash2 = "b".repeat(40);
        String hash3 = "c".repeat(40);
        String indexJson = "{\"objects\":{"
                + "\"minecraft/sounds/a.ogg\":{\"hash\":\"" + hash + "\",\"size\":100},"
                + "\"minecraft/lang/de_de.json\":{\"hash\":\"" + hash2 + "\",\"size\":50},"
                + "\"minecraft/textures/a.png\":{\"hash\":\"" + hash3 + "\",\"size\":25}}}";
        Path index = temp.resolve("index.json");
        Files.writeString(index, indexJson);
        VersionInstaller.AssetStats stats = VersionInstaller.applyAssetPolicy(AssetIndex.parse(indexJson), index,
                AssetPolicy.MINIMAL);
        assertEquals(3, stats.totalObjects());
        assertEquals(1, stats.keptObjects());
        assertEquals(2, stats.skippedObjects());
        assertEquals(175, stats.totalBytes());
        assertEquals(25, stats.keptBytes());
        assertEquals(150, stats.skippedBytes());
        String filtered = Files.readString(index);
        assertTrue(filtered.contains("minecraft/textures/a.png"));
        assertFalse(filtered.contains("minecraft/sounds/a.ogg"));
        assertFalse(filtered.contains("minecraft/lang/de_de.json"));
    }

    @Test
    void launcherCatalogDeclares263AndRequiresRealEvidenceForSupported() throws Exception {
        LauncherVersionCatalog catalog = new LauncherVersionCatalog();
        VersionDescriptor baseline = catalog.descriptor("1.21.1").orElseThrow();
        VersionDescriptor target = catalog.descriptor("26.3").orElseThrow();
        assertEquals("1.21.1", baseline.id());
        assertTrue(baseline.supported());
        assertEquals(io.mcai.version.SupportLevel.SUPPORTED, target.supportLevel());
        assertEquals(io.mcai.version.VersionRole.PRIMARY_TARGET, target.role());
        assertEquals(25, target.javaMajor());
        assertEquals("34", target.assetsIndex());
        assertTrue(target.realEvidence());
        assertTrue(catalog.warnings().isEmpty());
        var target2641 = catalog.descriptor("26.4.1").orElseThrow();
        assertEquals(io.mcai.version.SupportLevel.SUPPORTED, target2641.supportLevel());
        assertEquals("36", target2641.assetsIndex());
        var report2641 = catalog.detectCapabilities(target2641, true, true);
        assertTrue(report2641.callable(io.mcai.version.CapabilityId.CLIENT_WORLD_JOIN));
        assertTrue(report2641.callable(io.mcai.version.CapabilityId.ENCHANTING));
        assertTrue(report2641.callable(io.mcai.version.CapabilityId.ANVIL));
        assertTrue(report2641.callable(io.mcai.version.CapabilityId.FISHING));
        assertTrue(report2641.callable(io.mcai.version.CapabilityId.ENTITY_ATTACK));
        var report = catalog.detectCapabilities(target, true, true);
        assertTrue(report.callable(io.mcai.version.CapabilityId.CLIENT_WORLD_JOIN));
        assertTrue(report.callable(io.mcai.version.CapabilityId.PLAYER_STATE));
        assertTrue(report.callable(io.mcai.version.CapabilityId.WORLD_BLOCKS));
        assertTrue(report.callable(io.mcai.version.CapabilityId.MOVEMENT));
        assertTrue(report.callable(io.mcai.version.CapabilityId.CRAFTING));
        assertTrue(report.callable(io.mcai.version.CapabilityId.CONTAINER));
        assertTrue(report.callable(io.mcai.version.CapabilityId.ENTITY_ATTACK));
        assertFalse(report.degradations().isEmpty());
        var missing = catalog.detectCapabilities(baseline, false, false);
        assertEquals(io.mcai.version.CapabilityAvailability.UNAVAILABLE,
                missing.declaration(io.mcai.version.CapabilityId.PLAYER_STATE).orElseThrow().availability());
        assertEquals(io.mcai.version.MissingReason.ENVIRONMENT_MISSING,
                missing.missingReason(io.mcai.version.CapabilityId.PLAYER_STATE).orElseThrow().reason());
    }

    @Test
    void headlessDefaultAndRenderedSwitch(@TempDir Path temp) throws Exception {
        VersionJson version = VersionJson.parse(VERSION_JSON);
        Path root = temp.resolve("root");
        Files.createDirectories(root.resolve("libraries/a/b/1"));
        Files.writeString(root.resolve("libraries/a/b/1/b-1.jar"), "x");
        Files.createDirectories(root.resolve("versions/1.21.1"));
        Files.writeString(root.resolve("versions/1.21.1/1.21.1.jar"), "x");
        JavaInfo java = new JavaInfo(Path.of("/opt/java/bin/java"), 21, "openjdk", false);
        CommandBuilder.LaunchContext headlessContext = new CommandBuilder.LaunchContext(java, root, "1.21.1",
                version, temp.resolve("game"), root.resolve("assets"), temp.resolve("natives"), null,
                Account.offline("Tester"), 512, List.of(), List.of(), true);
        assertTrue(CommandBuilder.build(headlessContext).contains("-Dmcai.agent.headless=true"));
        CommandBuilder.LaunchContext renderedContext = new CommandBuilder.LaunchContext(java, root, "1.21.1",
                version, temp.resolve("game"), root.resolve("assets"), temp.resolve("natives"), null,
                Account.offline("Tester"), 512, List.of("--rendered"), List.of(), false);
        List<String> rendered = CommandBuilder.build(renderedContext);
        assertTrue(rendered.contains("-Dmcai.agent.headless=false"));
        assertFalse(rendered.contains("-Dmcai.agent.headless=true"));
        CommandBuilder.LaunchContext overrideContext = new CommandBuilder.LaunchContext(java, root, "1.21.1",
                version, temp.resolve("game"), root.resolve("assets"), temp.resolve("natives"), null,
                Account.offline("Tester"), 512, List.of("-Dmcai.agent.headless=false"), List.of(), true);
        List<String> overridden = CommandBuilder.build(overrideContext);
        assertTrue(overridden.contains("-Dmcai.agent.headless=false"));
        assertFalse(overridden.contains("-Dmcai.agent.headless=true"));
    }


    @Test
    void jvmProfilesDefaultStandardAndComboArgs() {
        assertEquals("standard", JvmProfiles.normalize(null));
        assertEquals("standard", JvmProfiles.normalize(""));
        assertEquals("combo", JvmProfiles.normalize(" COMBO "));
        assertEquals(java.util.List.of(), JvmProfiles.argsFor("standard"));
        assertEquals(java.util.List.of("-XX:ActiveProcessorCount=2", "-XX:+UseSerialGC"),
                JvmProfiles.argsFor("combo"));
        org.junit.jupiter.api.Assertions.assertThrows(LauncherException.class,
                () -> JvmProfiles.normalize("unknown"));
        assertEquals("combo", JvmProfiles.resolve(null, null, true));
        assertEquals("standard", JvmProfiles.resolve(null, null, false));
        assertEquals("standard", JvmProfiles.resolve("standard", null, true));
        assertEquals("standard", JvmProfiles.resolve(null, "standard", true));
        assertEquals("combo", JvmProfiles.resolve("combo", null, false));
        assertEquals("combo", JvmProfiles.resolve(null, "combo", false));
    }

    @Test
    void parseOptionsSupportsEqualsAndSpace() {
        var eq = Main.parseOptions(new String[]{"launch", "--jvm-profile=combo", "--rendered"});
        assertTrue(eq.get("jvm-profile").contains("combo"));
        assertTrue(eq.get("rendered").contains("true"));
        var spaced = Main.parseOptions(new String[]{"launch", "--jvm-profile", "combo", "--memory", "512"});
        assertEquals(java.util.List.of("combo"), spaced.get("jvm-profile"));
        assertEquals(java.util.List.of("512"), spaced.get("memory"));
    }
}
