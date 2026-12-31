# Mino LAN Offline (Forge 1.20.1 companion mod)

Minecraft's singleplayer integrated server always enables Mojang authentication
when a world is opened via **Open to LAN**. Mino is an offline launcher, so a
friend connecting from another Mino install is rejected with
`Invalid session` / «Недействительная сессия».

This tiny companion mod listens to Forge's `ServerAboutToStartEvent` and calls
`MinecraftServer.setUsesAuthentication(false)` for integrated servers only.
Dedicated servers are skipped and keep using `online-mode` from
`server.properties`.

- `displayTest="IGNORE_ALL_VERSION"` — clients without the mod can still join.
- Installed automatically by Mino before launching any Forge 1.20.1 version as
  `.minecraft/mods/mino-lan-offline-1.20.1.jar`.
- Excluded from the dedicated server mod sync in `src/online.rs`.
- Compiled against the SRG-named Forge 1.20.1 runtime:
  `usesAuthentication()` = `m_129797_`, `setUsesAuthentication(boolean)` =
  `m_129985_`.

Rebuild (from `mino-launcher/companion/lan-offline`):

```powershell
$jdk = "C:\Program Files\Eclipse Adoptium\jdk-17.0.21.10002-hotspot\bin"
$libs = "$env:APPDATA\.minecraft\libraries"
# compile with client jar + Forge libraries on the classpath (JDK 17)
# then jar the classes together with src/main/resources/META-INF/mods.toml:
# output: mino-lan-offline-1.20.1-1.0.0.jar
```

The compiled JAR is committed because the Rust launcher embeds it via
`include_bytes!` in `src/online.rs`.
