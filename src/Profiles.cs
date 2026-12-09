using System;
using System.Collections.Generic;
using System.Globalization;
using System.IO;
using System.Text;

namespace ArcBright
{
    // One profile the person saved under a name of their own.
    internal sealed class Profile
    {
        public string Name;
        public int Brightness = Settings.BrightnessDefault;
        public int Contrast = Settings.ContrastDefault;
        public int Gamma = Settings.GammaDefault;
        public int Saturation = Settings.SaturationDefault;   // same units as Settings, so AMD and NVIDIA read it the same way

        public bool Matches(Settings s)
        {
            return Brightness == s.Brightness && Contrast == s.Contrast && Gamma == s.Gamma && Saturation == s.Saturation;
        }
    }

    // The person's own profiles, in profiles.ini next to settings.ini:
    //   [Name]
    //   Brightness=5
    //   Contrast=90
    //   Gamma=160
    //   Saturation=120
    internal sealed class Profiles
    {
        public const int MaxNameLength = 40;

        private readonly List<Profile> items = new List<Profile>();

        // Set when the file exists but could not be read; then nothing is written over it.
        public string Error { get; private set; }

        public static string FilePath
        {
            get { return Path.Combine(Settings.Folder, "profiles.ini"); }
        }

        public IList<Profile> Items
        {
            get { return items.AsReadOnly(); }
        }

        public Profile Find(string name)
        {
            foreach (Profile p in items)
            {
                if (string.Equals(p.Name, name, StringComparison.OrdinalIgnoreCase))
                {
                    return p;
                }
            }
            return null;
        }

        public Profile FindMatch(Settings s)
        {
            foreach (Profile p in items)
            {
                if (p.Matches(s))
                {
                    return p;
                }
            }
            return null;
        }

        // Trimmed, one line, at most MaxNameLength characters; empty when nothing usable is left.
        public static string CleanName(string raw)
        {
            if (raw == null)
            {
                return "";
            }
            var sb = new StringBuilder(raw.Length);
            foreach (char c in raw)
            {
                sb.Append(char.IsControl(c) ? ' ' : c);
            }
            string name = sb.ToString().Trim();
            if (name.Length > MaxNameLength)
            {
                name = name.Substring(0, MaxNameLength).TrimEnd();
            }
            return name;
        }

        // Adds the profile, or replaces the one with the same name.
        public Profile Put(string name, Settings s)
        {
            name = CleanName(name);
            if (name.Length == 0)
            {
                throw new ArgumentException("empty name");
            }
            Profile p = Find(name);
            if (p == null)
            {
                p = new Profile();
                items.Add(p);
            }
            p.Name = name;
            p.Brightness = s.Brightness;
            p.Contrast = s.Contrast;
            p.Gamma = s.Gamma;
            p.Saturation = s.Saturation;
            Sort();
            return p;
        }

        public bool Rename(string oldName, string newName)
        {
            newName = CleanName(newName);
            Profile p = Find(oldName);
            Profile other = Find(newName);
            if (p == null || newName.Length == 0 || (other != null && other != p))
            {
                return false;
            }
            p.Name = newName;
            Sort();
            return true;
        }

        public bool Remove(string name)
        {
            Profile p = Find(name);
            return p != null && items.Remove(p);
        }

        private void Sort()
        {
            items.Sort((a, b) => string.Compare(a.Name, b.Name, StringComparison.CurrentCultureIgnoreCase));
        }

        public static Profiles Load()
        {
            return Load(FilePath);
        }

        public static Profiles Load(string path)
        {
            var result = new Profiles();
            string[] lines;
            try
            {
                if (!File.Exists(path))
                {
                    return result;
                }
                lines = File.ReadAllLines(path, Encoding.UTF8);
            }
            catch (Exception ex)
            {
                result.Error = ex.Message;
                return result;
            }

            Profile current = null;
            foreach (string raw in lines)
            {
                string line = raw.Trim();
                if (line.Length > 1 && line[0] == '[' && line[line.Length - 1] == ']')
                {
                    string name = CleanName(line.Substring(1, line.Length - 2));
                    current = null;
                    if (name.Length > 0 && result.Find(name) == null)
                    {
                        current = new Profile { Name = name };
                        result.items.Add(current);
                    }
                    continue;
                }
                int eq = line.IndexOf('=');
                if (current == null || eq <= 0)
                {
                    continue;
                }
                string key = line.Substring(0, eq).Trim();
                string text = line.Substring(eq + 1).Trim();
                if (key.Equals("Brightness", StringComparison.OrdinalIgnoreCase))
                {
                    current.Brightness = ReadInt(text, current.Brightness, Settings.BrightnessMin, Settings.BrightnessMax);
                }
                else if (key.Equals("Contrast", StringComparison.OrdinalIgnoreCase))
                {
                    current.Contrast = ReadInt(text, current.Contrast, Settings.ContrastMin, Settings.ContrastMax);
                }
                else if (key.Equals("Gamma", StringComparison.OrdinalIgnoreCase))
                {
                    current.Gamma = ReadInt(text, current.Gamma, Settings.GammaMin, Settings.GammaMax);
                }
                else if (key.Equals("Saturation", StringComparison.OrdinalIgnoreCase))
                {
                    current.Saturation = ReadInt(text, current.Saturation, Settings.SaturationMin, Settings.SaturationMax);
                }
            }
            result.Sort();
            return result;
        }

        // Throws when the file cannot be written, so the person can be told.
        public void Save()
        {
            Save(FilePath);
        }

        public void Save(string path)
        {
            if (Error != null)
            {
                throw new IOException(Error);
            }
            var sb = new StringBuilder();
            foreach (Profile p in items)
            {
                if (sb.Length > 0)
                {
                    sb.AppendLine();
                }
                sb.AppendLine("[" + p.Name + "]");
                sb.AppendLine("Brightness=" + p.Brightness.ToString(CultureInfo.InvariantCulture));
                sb.AppendLine("Contrast=" + p.Contrast.ToString(CultureInfo.InvariantCulture));
                sb.AppendLine("Gamma=" + p.Gamma.ToString(CultureInfo.InvariantCulture));
                sb.AppendLine("Saturation=" + p.Saturation.ToString(CultureInfo.InvariantCulture));
            }

            // Written next to the file first, so a crash half-way leaves the old profiles whole.
            string folder = Path.GetDirectoryName(path);
            if (!string.IsNullOrEmpty(folder))
            {
                Directory.CreateDirectory(folder);
            }
            string temp = path + ".tmp";
            File.WriteAllText(temp, sb.ToString(), Encoding.UTF8);
            if (File.Exists(path))
            {
                File.Replace(temp, path, null);
            }
            else
            {
                File.Move(temp, path);
            }
        }

        private static int ReadInt(string text, int fallback, int min, int max)
        {
            int value;
            if (int.TryParse(text, NumberStyles.Integer, CultureInfo.InvariantCulture, out value))
            {
                return Math.Max(min, Math.Min(max, value));
            }
            return fallback;
        }
    }
}
