package se.jaine;

import static org.junit.jupiter.api.Assertions.*;
import static org.junit.jupiter.api.Assumptions.assumeTrue;

import java.io.ByteArrayOutputStream;
import java.nio.charset.StandardCharsets;
import java.nio.file.Files;
import java.nio.file.Path;
import java.util.Comparator;
import java.util.List;
import java.util.Map;
import java.util.jar.JarEntry;
import java.util.jar.JarOutputStream;
import java.util.stream.Stream;
import org.junit.jupiter.api.AfterEach;
import org.junit.jupiter.api.BeforeEach;
import org.junit.jupiter.api.Test;

final class BuildScriptTest {
  private Path dir;
  private Path javaHome;

  @BeforeEach
  void setup() throws Exception {
    assumeTrue(Files.isExecutable(Path.of("/bin/bash")));
    javaHome = Path.of(System.getProperty("java.home"));
    assumeTrue(Files.isExecutable(javaHome.resolve("bin/javac")) && Files.isExecutable(javaHome.resolve("bin/jar")));
    Path candidate = Path.of("target", "build-script-regression").toAbsolutePath();
    Files.createDirectory(candidate);
    dir = candidate;
    Path bin = Files.createDirectory(dir.resolve("bin"));
    Path mvn = bin.resolve("mvn");
    Files.writeString(mvn, "#!/bin/bash\nprintf 'JAVA_HOME=%s\\n' \"$JAVA_HOME\"\nprintf '<%s>\\n' \"$@\"\n");
    assertTrue(mvn.toFile().setExecutable(true));
  }

  @AfterEach
  void cleanup() throws Exception {
    if (dir != null && Files.exists(dir)) {
      try (Stream<Path> paths = Files.walk(dir)) {
        for (Path path : paths.sorted(Comparator.reverseOrder()).toList()) Files.delete(path);
      }
    }
  }

  private record Result(int status, String output) {}

  private Result run(Map<String, String> environment, String... args) throws Exception {
    var command = new java.util.ArrayList<>(List.of("/bin/bash", "scripts/build.sh"));
    command.addAll(List.of(args));
    ProcessBuilder pb = new ProcessBuilder(command).redirectErrorStream(true);
    pb.environment().remove("EF_JAR");
    pb.environment().put("JAVA_HOME", javaHome.toString());
    pb.environment().put("PATH", dir.resolve("bin") + ":" + System.getenv("PATH"));
    pb.environment().putAll(environment);
    Process process = pb.start();
    ByteArrayOutputStream output = new ByteArrayOutputStream();
    process.getInputStream().transferTo(output);
    return new Result(process.waitFor(), output.toString(StandardCharsets.UTF_8));
  }

  @Test
  void defaultsKeepExplicitJavaHome() throws Exception {
    Result result = run(Map.of());
    assertEquals(0, result.status(), result.output());
    assertTrue(result.output().contains("JAVA_HOME=" + javaHome));
    assertFalse(result.output().contains("-Djaine.ef.jar="));
  }

  @Test
  void explicitJarIsValidatedAndPassedWithoutInstallation() throws Exception {
    Path jar = dir.resolve("framework with spaces.jar");
    try (JarOutputStream out = new JarOutputStream(Files.newOutputStream(jar))) {
      out.putNextEntry(new JarEntry("synthetic"));
      out.closeEntry();
    }
    Result result = run(Map.of("EF_JAR", jar.toString()), "-Djaine.ef.jar=incorrect");
    assertEquals(0, result.status(), result.output());
    assertTrue(result.output().contains("<-Djaine.ef.jar=" + jar + ">"));
    assertTrue(result.output().indexOf("<-Djaine.ef.jar=incorrect>")
        < result.output().indexOf("<-Djaine.ef.jar=" + jar + ">"));
    assertFalse(result.output().contains("install:install-file"));
  }

  @Test
  void invalidExplicitPathsAreRejectedBeforeMaven() throws Exception {
    Path badJar = dir.resolve("invalid.jar");
    Files.writeString(badJar, "not a jar");
    for (String path : List.of("", dir.resolve("missing.jar").toString(), badJar.toString())) {
      Result result = run(Map.of("EF_JAR", path));
      assertNotEquals(0, result.status());
      assertTrue(result.output().contains("EF_JAR"), result.output());
      assertFalse(result.output().contains("JAVA_HOME="), result.output());
    }
  }

  @Test
  void missingJavaHomeUsesExistingCandidate() throws Exception {
    List<Path> candidates = List.of(
        Path.of("/opt/homebrew/opt/openjdk/libexec/openjdk.jdk/Contents/Home"),
        Path.of("/Applications/2c8 Apps.app/Contents/PlugIns/bundled.jdk/Contents/Home"));
    Path expected = candidates.stream().filter(p -> Files.isExecutable(p.resolve("bin/javac"))).findFirst().orElse(null);
    assumeTrue(expected != null);
    Result result = run(Map.of("JAVA_HOME", dir.resolve("missing-java").toString()));
    assertEquals(0, result.status(), result.output());
    assertTrue(result.output().contains("JAVA_HOME=" + expected), result.output());
  }
}
