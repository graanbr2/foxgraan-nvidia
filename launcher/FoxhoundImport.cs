using System;
using System.IO;

namespace Foxhound
{
    // Work on a copy. Driver-specific binaries and completion markers are made in the new cache.
    static class FoxhoundImport
    {
        static readonly string[] pipelineFiles = {
            "known-shaders.bin", "known-pipelines.bin", "static-samplers.txt", "early-pipelines.txt",
        };

        public static string Copy(string cache, string data, string profile)
        {
            try
            {
                string source = Store.PreviousCacheDir();
                Import(Path.Combine(source, "pipelines"), Path.Combine(cache, "pipelines"), pipelineFiles);
                Import(Path.Combine(source, "shaders"), Path.Combine(cache, "shaders"), null);
                string sourceProfile = Path.Combine(Store.VictoryDir, profile);
                if (Path.GetFullPath(data).TrimEnd('\\').Equals(Path.Combine(Store.Dir, profile), StringComparison.OrdinalIgnoreCase))
                    Import(sourceProfile, data, null);
                return "Foxhound import checked. Existing Foxgraan-NVIDIA files take precedence.";
            }
            catch (IOException e) { return "Foxhound import incomplete: " + e.Message; }
            catch (UnauthorizedAccessException e) { return "Foxhound import incomplete: " + e.Message; }
            catch (ArgumentException e) { return "Foxhound import incomplete: " + e.Message; }
        }

        static void Import(string source, string target, string[] files)
        {
            if (Directory.Exists(target) || !Directory.Exists(source) || IsLink(source)) return;
            string scratch = target + ".import-" + Guid.NewGuid().ToString("N");
            Directory.CreateDirectory(scratch);
            try
            {
                if (files == null) CopyTree(source, scratch);
                else foreach (string name in files) CopyFile(Path.Combine(source, name), Path.Combine(scratch, name));
                Directory.Move(scratch, target);
            }
            finally
            {
                if (Directory.Exists(scratch)) Directory.Delete(scratch, true);
            }
        }

        static bool IsLink(string path)
        {
            return (File.GetAttributes(path) & FileAttributes.ReparsePoint) != 0;
        }

        static void CopyTree(string source, string target)
        {
            foreach (string file in Directory.EnumerateFiles(source))
                CopyFile(file, Path.Combine(target, Path.GetFileName(file)));
            foreach (string dir in Directory.EnumerateDirectories(source))
            {
                if (IsLink(dir)) continue;
                string child = Path.Combine(target, Path.GetFileName(dir));
                Directory.CreateDirectory(child);
                CopyTree(dir, child);
            }
        }

        static void CopyFile(string source, string target)
        {
            if (File.Exists(source) && !IsLink(source)) File.Copy(source, target);
        }
    }
}
