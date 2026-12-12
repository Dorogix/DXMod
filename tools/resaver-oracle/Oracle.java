import java.nio.file.*;
import java.util.*;
import java.util.stream.*;
import resaver.ProgressModel;
import resaver.ess.*;
import resaver.ess.papyrus.*;

/**
 * DXMod save doctor: the ReSaver-library oracle (FallrimTools, D:\Program Files\FallrimTools).
 * Runs ReSaver's own cleaning on a COPY of a save and writes ReSaver's output to a new file;
 * the Rust test `ess::real::resaver_library_oracles` compares DXMod's cleaner with it byte for byte.
 *
 * usage: Oracle <in.ess> <out.ess> [unattached] [undefined] [zero=ScriptA,ScriptB]
 *   unattached = Papyrus.removeUnattachedInstances()            (ReSaver «Remove unattached instances»)
 *   undefined  = removeUndefinedElements() + terminateUndefinedThreads() (ReSaver «Remove undefined elements»)
 *   zero=...   = ActiveScript.zero() («Terminate», as ReSaver's thread menu does it) of the threads with a
 *                stack whose entry frame runs one of the scripts (zeroing a thread without a stack or an
 *                already terminated one writes nothing, so they need no filter)
 */
public class Oracle {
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
        Path in = Paths.get(a[0]), out = Paths.get(a[1]);
        if (Files.exists(out)) throw new IllegalStateException("output exists: " + out);
        ESS ess = ESS.readESS(in, new ModelBuilder(new ProgressModel())).ESS;
        if (ess.isBroken()) throw new IllegalStateException("input is broken");
        Papyrus p = ess.getPapyrus();
        for (int i = 2; i < a.length; i++) {
            String f = a[i];
            if (f.equals("unattached")) {
                System.out.println("removeUnattachedInstances: " + p.removeUnattachedInstances().size());
            } else if (f.equals("undefined")) {
                Set<PapyrusElement> r = p.removeUndefinedElements();
                Set<ActiveScript> t = p.terminateUndefinedThreads();
                System.out.println("removeUndefinedElements: " + r.size() + " terminateUndefinedThreads: " + t.size());
            } else if (f.startsWith("zero=")) {
                Set<String> want = Arrays.stream(f.substring(5).split(",")).map(String::toLowerCase).collect(Collectors.toSet());
                List<ActiveScript> targets = p.getActiveScripts().values().stream()
                    .filter(t -> t.getStackFrames() != null && !t.getStackFrames().isEmpty())
                    .filter(t -> want.contains(t.getStackFrames().get(0).getScriptName().toString().toLowerCase()))
                    .collect(Collectors.toList());
                targets.forEach(ActiveScript::zero);
                System.out.println("zeroed: " + targets.size());
            }
        }
        ESS.writeESS(ess, out, false);
        System.out.println("written " + out + " size=" + Files.size(out));
    }
}
