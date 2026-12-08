using System;
using System.Collections.Generic;
using System.Runtime.InteropServices;
using System.Text;

namespace ArcBright
{
    // Colour saturation on NVIDIA cards through NVAPI (nvapi64.dll, installed with every
    // GeForce driver). It is the same setting as Digital vibrance under Adjust desktop
    // colour settings in the NVIDIA Control Panel.
    internal sealed class NvidiaColor : IDisposable
    {
        private const int NVAPI_OK = 0;
        private const int NVAPI_NVIDIA_DEVICE_NOT_FOUND = -6;

        // NVAPI hands out its functions by id, through nvapi_QueryInterface.
        private const uint IdInitialize = 0x0150E828;
        private const uint IdUnload = 0xD22BDD7E;
        private const uint IdEnumNvidiaDisplayHandle = 0x9ABDD40D;
        private const uint IdGetAssociatedNvidiaDisplayName = 0x22A78B05;
        private const uint IdGetDVCInfo = 0x4085DE45;
        private const uint IdSetDVCLevel = 0x172409B4;
        private const uint IdGetDVCInfoEx = 0x0E45002D;
        private const uint IdSetDVCLevelEx = 0x4A82C2B1;

        [StructLayout(LayoutKind.Sequential)]
        private struct DvcInfo
        {
            public uint Version;
            public int Current;
            public int Min;
            public int Max;
        }

        [StructLayout(LayoutKind.Sequential)]
        private struct DvcInfoEx
        {
            public uint Version;
            public int Current;
            public int Min;
            public int Max;
            public int Default;
        }

        private static readonly uint DvcInfoVersion = (uint)Marshal.SizeOf(typeof(DvcInfo)) | 0x10000;
        private static readonly uint DvcInfoExVersion = (uint)Marshal.SizeOf(typeof(DvcInfoEx)) | 0x10000;

        [UnmanagedFunctionPointer(CallingConvention.Cdecl)]
        private delegate int InitializeFn();

        [UnmanagedFunctionPointer(CallingConvention.Cdecl)]
        private delegate int UnloadFn();

        [UnmanagedFunctionPointer(CallingConvention.Cdecl)]
        private delegate int EnumDisplayFn(uint index, out IntPtr display);

        [UnmanagedFunctionPointer(CallingConvention.Cdecl)]
        private delegate int DisplayNameFn(IntPtr display, [Out] byte[] name);

        [UnmanagedFunctionPointer(CallingConvention.Cdecl)]
        private delegate int GetDvcFn(IntPtr display, uint output, ref DvcInfo info);

        [UnmanagedFunctionPointer(CallingConvention.Cdecl)]
        private delegate int SetDvcFn(IntPtr display, uint output, int level);

        [UnmanagedFunctionPointer(CallingConvention.Cdecl)]
        private delegate int GetDvcExFn(IntPtr display, uint output, ref DvcInfoEx info);

        [UnmanagedFunctionPointer(CallingConvention.Cdecl)]
        private delegate int SetDvcExFn(IntPtr display, uint output, ref DvcInfoEx info);

        [DllImport("nvapi64.dll", EntryPoint = "nvapi_QueryInterface", CallingConvention = CallingConvention.Cdecl)]
        private static extern IntPtr QueryInterface(uint id);

        // What the driver reports for one screen. Extended is the newer call: it also gives
        // the driver's normal level and allows less colour than normal.
        public struct Levels
        {
            public int Current;
            public int Default;
            public int Min;
            public int Max;
            public bool Extended;
        }

        private readonly Recovery recovery;
        private readonly Dictionary<string, Levels> saved = new Dictionary<string, Levels>(StringComparer.OrdinalIgnoreCase);
        private readonly HashSet<string> applied = new HashSet<string>(StringComparer.OrdinalIgnoreCase);
        private bool initialized;
        private UnloadFn unload;
        private EnumDisplayFn enumDisplay;
        private DisplayNameFn displayName;
        private GetDvcFn getDvc;
        private SetDvcFn setDvc;
        private GetDvcExFn getDvcEx;
        private SetDvcExFn setDvcEx;

        public bool Available { get; private set; }
        public string Error { get; private set; }

        public NvidiaColor(Recovery recovery)
        {
            this.recovery = recovery;
            try
            {
                InitializeFn initialize = Function<InitializeFn>(IdInitialize);
                if (initialize == null)
                {
                    Error = "NVIDIA driver too old";
                    return;
                }
                int rc = initialize();
                if (rc == NVAPI_NVIDIA_DEVICE_NOT_FOUND)
                {
                    Error = "no NVIDIA card";
                    return;
                }
                if (rc != NVAPI_OK)
                {
                    Error = "NVAPI error " + rc;
                    return;
                }
                initialized = true;
                unload = Function<UnloadFn>(IdUnload);
                enumDisplay = Function<EnumDisplayFn>(IdEnumNvidiaDisplayHandle);
                displayName = Function<DisplayNameFn>(IdGetAssociatedNvidiaDisplayName);
                getDvc = Function<GetDvcFn>(IdGetDVCInfo);
                setDvc = Function<SetDvcFn>(IdSetDVCLevel);
                getDvcEx = Function<GetDvcExFn>(IdGetDVCInfoEx);
                setDvcEx = Function<SetDvcExFn>(IdSetDVCLevelEx);
                bool canStandard = getDvc != null && setDvc != null;
                bool canExtended = getDvcEx != null && setDvcEx != null;
                if (enumDisplay == null || displayName == null || (!canStandard && !canExtended))
                {
                    Error = "NVIDIA driver too old";
                    return;
                }
                Available = Displays().Count > 0;
                if (!Available)
                {
                    Error = "no screen on the NVIDIA card";
                }
            }
            catch (DllNotFoundException)
            {
                Error = "no NVIDIA driver";
            }
            catch (EntryPointNotFoundException)
            {
                Error = "NVIDIA driver too old";
            }
            catch (Exception ex)
            {
                Error = ex.Message;
            }
        }

        private static T Function<T>(uint id) where T : class
        {
            IntPtr pointer = QueryInterface(id);
            return pointer == IntPtr.Zero ? null : Marshal.GetDelegateForFunctionPointer(pointer, typeof(T)) as T;
        }

        // The NVIDIA displays by their Windows screen name, such as \\.\DISPLAY1. Read fresh
        // every time, because the handles change when screens come and go.
        private Dictionary<string, IntPtr> Displays()
        {
            var result = new Dictionary<string, IntPtr>(StringComparer.OrdinalIgnoreCase);
            for (uint i = 0; i < 64; i++)
            {
                IntPtr handle;
                if (enumDisplay(i, out handle) != NVAPI_OK)
                {
                    break;
                }
                var buffer = new byte[64];
                if (displayName(handle, buffer) != NVAPI_OK)
                {
                    continue;
                }
                int length = Array.IndexOf(buffer, (byte)0);
                string name = Encoding.ASCII.GetString(buffer, 0, length < 0 ? buffer.Length : length);
                if (name.Length > 0 && !result.ContainsKey(name))
                {
                    result[name] = handle;
                }
            }
            return result;
        }

        private IntPtr FindHandle(string device)
        {
            IntPtr handle;
            return device != null && Displays().TryGetValue(device, out handle) ? handle : IntPtr.Zero;
        }

        private bool Read(IntPtr handle, out Levels levels)
        {
            levels = new Levels();
            if (getDvcEx != null && setDvcEx != null)
            {
                var ex = new DvcInfoEx { Version = DvcInfoExVersion };
                if (getDvcEx(handle, 0, ref ex) == NVAPI_OK && ex.Min < ex.Max && ex.Min <= ex.Default && ex.Default <= ex.Max)
                {
                    levels = new Levels { Current = ex.Current, Default = ex.Default, Min = ex.Min, Max = ex.Max, Extended = true };
                    return true;
                }
            }
            if (getDvc != null && setDvc != null)
            {
                var info = new DvcInfo { Version = DvcInfoVersion };
                if (getDvc(handle, 0, ref info) == NVAPI_OK && info.Min < info.Max)
                {
                    // The older call gives no normal level: its lowest is the driver's normal
                    // (50 % in the NVIDIA Control Panel), so it can add colour but not take it away.
                    levels = new Levels { Current = info.Current, Default = info.Min, Min = info.Min, Max = info.Max, Extended = false };
                    return true;
                }
            }
            return false;
        }

        private bool Write(IntPtr handle, Levels levels, int level)
        {
            if (levels.Extended)
            {
                var ex = new DvcInfoEx { Version = DvcInfoExVersion, Current = level, Min = levels.Min, Max = levels.Max, Default = levels.Default };
                return setDvcEx(handle, 0, ref ex) == NVAPI_OK;
            }
            return setDvc(handle, 0, level) == NVAPI_OK;
        }

        public bool Read(string device, out Levels levels)
        {
            levels = new Levels();
            IntPtr handle = Available ? FindHandle(device) : IntPtr.Zero;
            return handle != IntPtr.Zero && Read(handle, out levels);
        }

        // Puts a level back, for example one an earlier run left changed.
        public bool SetLevel(string device, int level, bool extended)
        {
            IntPtr handle = Available ? FindHandle(device) : IntPtr.Zero;
            Levels levels;
            if (handle == IntPtr.Zero || !Read(handle, out levels) || levels.Extended != extended)
            {
                return false;
            }
            return Write(handle, levels, Math.Max(levels.Min, Math.Min(levels.Max, level)));
        }

        // ArcBright's colour setting to the driver's level: 100 = normal, 0 = grey,
        // 200 = the most the driver allows (100 % digital vibrance).
        public static int ToLevel(int value, Levels levels)
        {
            double level = value >= 100
                ? levels.Default + (value - 100) / 100.0 * (levels.Max - levels.Default)
                : levels.Default - (100 - value) / 100.0 * (levels.Default - levels.Min);
            return Math.Max(levels.Min, Math.Min(levels.Max, (int)Math.Round(level)));
        }

        // Sets the digital vibrance of the NVIDIA display that shows this screen.
        public bool Apply(string device, int value)
        {
            IntPtr handle = Available ? FindHandle(device) : IntPtr.Zero;
            if (handle == IntPtr.Zero)
            {
                return false;
            }
            Levels original;
            if (!saved.TryGetValue(device, out original))
            {
                if (!Read(handle, out original))
                {
                    return false;
                }
                saved[device] = original;
            }
            int wanted = ToLevel(value, original);
            if (wanted == original.Current && !applied.Contains(device))
            {
                return true;
            }
            recovery.SaveVibrance(device, original.Current, original.Extended);
            if (Write(handle, original, wanted))
            {
                applied.Add(device);
                return true;
            }
            return false;
        }

        public void RestoreAll()
        {
            if (applied.Count > 0)
            {
                Dictionary<string, IntPtr> displays = Displays();
                foreach (string device in applied)
                {
                    Levels original;
                    IntPtr handle;
                    if (saved.TryGetValue(device, out original) && displays.TryGetValue(device, out handle)
                        && Write(handle, original, original.Current))
                    {
                        recovery.ClearVibrance(device);
                    }
                    // If it could not be put back, the file stays and the next start restores it.
                }
            }
            applied.Clear();
            saved.Clear();
        }

        public IEnumerable<string> Describe()
        {
            foreach (KeyValuePair<string, IntPtr> d in Displays())
            {
                var line = new StringBuilder(d.Key);
                if (getDvc != null)
                {
                    var info = new DvcInfo { Version = DvcInfoVersion };
                    int rc = getDvc(d.Value, 0, ref info);
                    line.AppendFormat(" | standard rc={0} current={1} range={2}..{3}", rc, info.Current, info.Min, info.Max);
                }
                if (getDvcEx != null)
                {
                    var ex = new DvcInfoEx { Version = DvcInfoExVersion };
                    int rc = getDvcEx(d.Value, 0, ref ex);
                    line.AppendFormat(" | extended rc={0} current={1} default={2} range={3}..{4}", rc, ex.Current, ex.Default, ex.Min, ex.Max);
                }
                yield return line.ToString();
            }
        }

        public void Dispose()
        {
            if (initialized)
            {
                try
                {
                    if (unload != null)
                    {
                        unload();
                    }
                }
                catch (Exception)
                {
                }
                initialized = false;
                Available = false;
            }
        }
    }
}
