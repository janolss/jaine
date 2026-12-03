package se.jaine;

import static org.junit.jupiter.api.Assertions.assertArrayEquals;
import static org.junit.jupiter.api.Assertions.assertNotNull;
import static org.junit.jupiter.api.Assertions.assertEquals;
import static org.junit.jupiter.api.Assertions.assertThrows;
import static org.junit.jupiter.api.Assertions.assertFalse;
import static org.junit.jupiter.api.Assertions.assertNull;
import static org.junit.jupiter.api.Assertions.assertTrue;

import java.util.List;

import java.io.InputStream;
import java.nio.charset.StandardCharsets;
import org.junit.jupiter.api.Test;

final class PluginConfigTest {
  @Test
  void runtimeConnectionIsPrivateAndRequiresSafeAddress() throws Exception {
    var field = JaineConfig.class.getDeclaredField("runtimeConnection");
    field.setAccessible(true);
    Object previous = field.get(null);
    try {
      JaineConfig.connect("http://127.0.0.1:1234/", "synthetic-token");
      assertEquals("http://127.0.0.1:1234", JaineConfig.connection().baseUrl());
      assertEquals("synthetic-token", JaineConfig.connection().token());
      assertFalse(JaineConfig.connection().toString().contains("synthetic-token"));
      assertThrows(IllegalArgumentException.class, () -> JaineConfig.connect("http://example.test", "token"));
      assertThrows(IllegalArgumentException.class, () -> JaineConfig.connect("https://user@example.test", "token"));
      assertThrows(IllegalArgumentException.class, () -> JaineConfig.connect("http://127.0.0.1", "bad token"));
      assertEquals("http://127.0.0.1:1234", JaineConfig.connection().baseUrl());
    } finally {
      field.set(null, previous);
    }
  }

  private static void restore(String key, String value) {
    if (value == null) System.clearProperty(key); else System.setProperty(key, value);
  }

  @Test
  void theWebAgentIsFoundThroughItsPrivateFileUnlessSomethingElseIsSet() throws Exception {
    org.junit.jupiter.api.Assumptions.assumeTrue(
        java.nio.file.FileSystems.getDefault().supportedFileAttributeViews().contains("posix"));
    var field = JaineConfig.class.getDeclaredField("runtimeConnection");
    field.setAccessible(true);
    Object previous = field.get(null);
    String oldFile = System.getProperty("jaine.agent.file");
    String oldUrl = System.getProperty("jaine.agent.baseUrl"), oldToken = System.getProperty("jaine.agent.token");
    java.nio.file.Path dir = java.nio.file.Files.createTempDirectory("jaine-agent-file");
    java.nio.file.Path file = dir.resolve("agent.json");
    String alive = "{\"baseUrl\":\"http://127.0.0.1:4321\",\"token\":\"found-token\",\"pid\":"
        + ProcessHandle.current().pid() + "}";
    try {
      field.set(null, null);
      System.clearProperty("jaine.agent.baseUrl");
      System.clearProperty("jaine.agent.token");
      System.setProperty("jaine.agent.file", file.toString());
      assertEquals("dev-change-me", JaineConfig.connection().token(), "no file: the packaged defaults");

      java.nio.file.Files.writeString(file, alive);
      java.nio.file.Files.setPosixFilePermissions(file, java.util.Set.of(
          java.nio.file.attribute.PosixFilePermission.OWNER_READ,
          java.nio.file.attribute.PosixFilePermission.OWNER_WRITE));
      assertEquals("http://127.0.0.1:4321", JaineConfig.connection().baseUrl());
      assertEquals("found-token", JaineConfig.connection().token());

      java.nio.file.Files.setPosixFilePermissions(file, java.util.Set.of(
          java.nio.file.attribute.PosixFilePermission.OWNER_READ,
          java.nio.file.attribute.PosixFilePermission.OWNER_WRITE,
          java.nio.file.attribute.PosixFilePermission.GROUP_READ));
      assertEquals("dev-change-me", JaineConfig.connection().token(), "a file others can read is not trusted");

      for (String bad : new String[] {
          alive.replace("http://127.0.0.1:4321", "http://example.test"),
          alive.replace("found-token", "bad token"),
          alive.replaceAll("\"pid\":\\d+", "\"pid\":999999999"),
          "not json"}) {
        java.nio.file.Files.writeString(file, bad);
        java.nio.file.Files.setPosixFilePermissions(file, java.util.Set.of(
            java.nio.file.attribute.PosixFilePermission.OWNER_READ,
            java.nio.file.attribute.PosixFilePermission.OWNER_WRITE));
        assertEquals("dev-change-me", JaineConfig.connection().token(), bad);
      }

      java.nio.file.Files.writeString(file, alive);
      java.nio.file.Files.setPosixFilePermissions(file, java.util.Set.of(
          java.nio.file.attribute.PosixFilePermission.OWNER_READ,
          java.nio.file.attribute.PosixFilePermission.OWNER_WRITE));
      System.setProperty("jaine.agent.token", "explicit");
      assertEquals("explicit", JaineConfig.connection().token(), "system properties win");
      System.clearProperty("jaine.agent.token");
      JaineConfig.connect("http://127.0.0.1:9999", "typed");
      assertEquals("typed", JaineConfig.connection().token(), "what the user typed wins");
    } finally {
      field.set(null, previous);
      restore("jaine.agent.file", oldFile);
      restore("jaine.agent.baseUrl", oldUrl);
      restore("jaine.agent.token", oldToken);
      java.nio.file.Files.deleteIfExists(file);
      java.nio.file.Files.deleteIfExists(dir);
    }
  }

  private static String diagnose(java.nio.file.Path file) {
    try {
      return "size=" + java.nio.file.Files.size(file) + " regular=" + java.nio.file.Files.isRegularFile(file,
          java.nio.file.LinkOption.NOFOLLOW_LINKS) + " bytes=" + java.nio.file.Files.readAllBytes(file).length
          + " owner=" + java.nio.file.Files.getOwner(file);
    } catch (Exception ex) { return ex.toString(); }
  }

  private static JaineConfig.AclRule allow(String who) { return new JaineConfig.AclRule(true, who); }

  @Test
  void aclDecisionAcceptsOnlyOwnerSystemAndAdministrators() {
    String me = "PC\\alice";
    assertTrue(JaineConfig.aclIsPrivate(me, List.of(allow("PC\\alice"))));
    assertTrue(JaineConfig.aclIsPrivate(me, List.of(allow("pc\\ALICE"), allow("NT AUTHORITY\\SYSTEM"),
        allow("BUILTIN\\Administrators"))));
    assertTrue(JaineConfig.aclIsPrivate(me, List.of()));
    assertTrue(JaineConfig.aclIsPrivate(me, List.of(new JaineConfig.AclRule(false, "BUILTIN\\Users"))),
        "deny entries do not grant access");
    assertFalse(JaineConfig.aclIsPrivate(me, List.of(allow("PC\\alice"), allow("BUILTIN\\Users"))));
    assertFalse(JaineConfig.aclIsPrivate(me, List.of(allow("Everyone"))));
    assertFalse(JaineConfig.aclIsPrivate(me, List.of(allow("PC\\bob"))));
    assertFalse(JaineConfig.aclIsPrivate(me, List.of(allow(null))));
    assertFalse(JaineConfig.aclIsPrivate(null, List.of()));
  }

  @Test
  void theWebAgentFileIsCheckedWithItsAclWhereThereIsNoPosixView() throws Exception {
    var fs = java.nio.file.FileSystems.getDefault().supportedFileAttributeViews();
    org.junit.jupiter.api.Assumptions.assumeTrue(fs.contains("acl") && !fs.contains("posix"));
    String oldFile = System.getProperty("jaine.agent.file");
    java.nio.file.Path dir = java.nio.file.Files.createTempDirectory("jaine-agent-acl");
    java.nio.file.Path file = dir.resolve("agent.json");
    try {
      System.setProperty("jaine.agent.file", file.toString());
      java.nio.file.Files.writeString(file, "{\"baseUrl\":\"http://127.0.0.1:4321\",\"token\":\"found-token\",\"pid\":"
          + ProcessHandle.current().pid() + "}");
      var view = java.nio.file.Files.getFileAttributeView(file, java.nio.file.attribute.AclFileAttributeView.class);
      var me = file.getFileSystem().getUserPrincipalLookupService().lookupPrincipalByName(System.getProperty("user.name"));
      var users = file.getFileSystem().getUserPrincipalLookupService().lookupPrincipalByName("BUILTIN\\Users");
      var entry = java.nio.file.attribute.AclEntry.newBuilder()
          .setType(java.nio.file.attribute.AclEntryType.ALLOW).setPrincipal(me)
          .setPermissions(java.nio.file.attribute.AclEntryPermission.READ_DATA,
              java.nio.file.attribute.AclEntryPermission.WRITE_DATA,
              java.nio.file.attribute.AclEntryPermission.READ_ATTRIBUTES,
              java.nio.file.attribute.AclEntryPermission.READ_ACL,
              java.nio.file.attribute.AclEntryPermission.SYNCHRONIZE).build();
      view.setAcl(List.of(entry));
      assertNotNull(JaineConfig.announcedAgent(), "only the owner may read: " + diagnose(file));

      view.setAcl(List.of(entry, java.nio.file.attribute.AclEntry.newBuilder(entry).setPrincipal(users).build()));
      assertNull(JaineConfig.announcedAgent(), "another principal may read");
    } finally {
      restore("jaine.agent.file", oldFile);
      java.nio.file.Files.deleteIfExists(file);
      java.nio.file.Files.deleteIfExists(dir);
    }
  }

  @Test
  void packagedConfigurationContainsOnlyPublicDefaults() throws Exception {
    try (InputStream config = JaineConfig.class.getResourceAsStream("/jaine.properties")) {
      assertNotNull(config);
      assertArrayEquals(("jaine.agent.baseUrl=http://127.0.0.1:8787\n"
          + "jaine.agent.token=dev-change-me\n").getBytes(StandardCharsets.UTF_8), config.readAllBytes(),
          "Configure the agent at run time, not in the packaged configuration");
    }
  }
}
