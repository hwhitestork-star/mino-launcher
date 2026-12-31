package mino.lanoffline;

import net.minecraft.server.MinecraftServer;
import net.minecraft.server.dedicated.DedicatedServer;
import net.minecraftforge.common.MinecraftForge;
import net.minecraftforge.event.server.ServerAboutToStartEvent;
import net.minecraftforge.eventbus.api.SubscribeEvent;
import net.minecraftforge.fml.common.Mod;

/**
 * Mino LAN Offline companion mod (Forge 1.20.1).
 *
 * Minecraft's integrated (singleplayer) server always starts with Mojang
 * authentication enabled, so friends using an offline launcher account get
 * "Invalid session" when joining a world opened via "Open to LAN".
 *
 * Mino is an offline launcher, therefore the integrated server is switched to
 * offline mode as soon as it starts. Dedicated servers are left untouched and
 * keep using online-mode from server.properties.
 *
 * Compiled against the SRG-named Forge 1.20.1 runtime:
 *   usesAuthentication()            -> m_129797_
 *   setUsesAuthentication(boolean)  -> m_129985_
 */
@Mod(MinoLanOffline.MOD_ID)
public final class MinoLanOffline {
    public static final String MOD_ID = "minolanoffline";

    public MinoLanOffline() {
        MinecraftForge.EVENT_BUS.register(this);
    }

    @SubscribeEvent
    public void onServerAboutToStart(ServerAboutToStartEvent event) {
        MinecraftServer server = event.getServer();
        if (!(server instanceof DedicatedServer)) {
            server.m_129985_(false);
        }
    }
}
