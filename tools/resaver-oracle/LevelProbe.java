import java.nio.file.*;
import java.util.*;
import java.util.logging.*;
import resaver.ProgressModel;
import resaver.ess.*;

/**
 * DXMod «Поднять уровень»: reads a COPY of a save with ReSaver's own library (FallrimTools,
 * D:\Program Files\FallrimTools) and reports what ReSaver sees, so the Rust test
 * `ess::real::level_up_real_saves` can compare the untouched save with the levelled one:
 * the header XP, whether the save is broken, the parse status of the player's ACHR 00000014
 * (ReSaver never fully parses it: «Failed to read ACHR 00000014») and, with an output path,
 * ReSaver's unchanged rewrite of the file (which must equal the input byte for byte).
 *
 * usage: LevelProbe <in.ess> [<out.ess>]
 */
public class LevelProbe {
    public static void main(String[] a) {
        // ReSaver's model keeps worker threads alive after an error: always exit explicitly.
        try {
            run(a);
            System.exit(0);
        } catch (Throwable t) {
            t.printStackTrace();
            System.exit(1);
        }
    }

    static void run(String[] a) throws Exception {
        List<String> warnings = Collections.synchronizedList(new ArrayList<>());
        Logger root = Logger.getLogger("");
        for (Handler h : root.getHandlers()) root.removeHandler(h);
        root.addHandler(new Handler() {
            public void publish(LogRecord r) {
                if (r.getLevel().intValue() >= Level.WARNING.intValue()) warnings.add(String.valueOf(r.getMessage()));
            }
            public void flush() {}
            public void close() {}
        });
        Path in = Paths.get(a[0]);
        ESS ess = ESS.readESS(in, new ModelBuilder(new ProgressModel())).ESS;
        Header h = ess.getHeader();
        System.out.println("header level=" + h.LEVEL + " xp=" + h.CURRENT_XP + " needed=" + h.NEEDED_XP);
        System.out.println("broken=" + ess.isBroken());
        System.out.println("changeforms=" + ess.getChangeForms().size());
        ESS.ESSContext ctx = ess.getContext();
        ChangeForm cf = ess.getChangeForms().getChangeForm(ctx.makeRefID(0x400014));
        ChangeFormData d = cf.getData(Optional.empty(), ctx, true);
        System.out.println("player type=" + cf.getType() + " parser=" + d.getClass().getSimpleName()
            + " unparsed=" + (d instanceof GeneralElement && ((GeneralElement) d).hasUnparsed()));
        synchronized (warnings) {
            for (String w : warnings) if (w.contains("ACHR")) System.out.println("warning: " + w);
        }
        if (a.length > 1) {
            Path out = Paths.get(a[1]);
            if (Files.exists(out)) throw new IllegalStateException("output exists: " + out);
            ESS.writeESS(ess, out, false);
            System.out.println("written " + Files.size(out));
        }
    }
}
