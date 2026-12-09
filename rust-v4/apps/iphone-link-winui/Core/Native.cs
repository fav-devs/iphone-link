using System.Runtime.CompilerServices;
using System.Runtime.InteropServices;

namespace IPhoneLink.Core;

/// <summary>
/// The engine DLL's C functions (rust-v4/apps/iphone-link-win-core,
/// include/IPhoneLinkWinCore.h).
/// </summary>
internal static unsafe partial class Native
{
    private const string Dll = "iphone_link_win_core";

    [LibraryImport(Dll, EntryPoint = "ipl_start")]
    [UnmanagedCallConv(CallConvs = new[] { typeof(CallConvCdecl) })]
    internal static partial void Start(nint ctx, delegate* unmanaged[Cdecl]<nint, byte*, void> callback);

    [LibraryImport(Dll, EntryPoint = "ipl_command")]
    [UnmanagedCallConv(CallConvs = new[] { typeof(CallConvCdecl) })]
    internal static partial byte* Command(byte* json);

    [LibraryImport(Dll, EntryPoint = "ipl_string_free")]
    [UnmanagedCallConv(CallConvs = new[] { typeof(CallConvCdecl) })]
    internal static partial void StringFree(byte* s);

    [LibraryImport(Dll, EntryPoint = "ipl_pointer")]
    [UnmanagedCallConv(CallConvs = new[] { typeof(CallConvCdecl) })]
    internal static partial void Pointer(int kind, float nx, float ny);

    [LibraryImport(Dll, EntryPoint = "ipl_wheel")]
    [UnmanagedCallConv(CallConvs = new[] { typeof(CallConvCdecl) })]
    internal static partial void Wheel(float nx, float ny, int dx, int dy, [MarshalAs(UnmanagedType.U1)] bool ctrl);

    [LibraryImport(Dll, EntryPoint = "ipl_key")]
    [UnmanagedCallConv(CallConvs = new[] { typeof(CallConvCdecl) })]
    internal static partial void Key(
        int kind,
        ushort vk,
        [MarshalAs(UnmanagedType.U1)] bool ctrl,
        [MarshalAs(UnmanagedType.U1)] bool alt,
        [MarshalAs(UnmanagedType.U1)] bool shift,
        [MarshalAs(UnmanagedType.U1)] bool repeat);

    [LibraryImport(Dll, EntryPoint = "ipl_char")]
    [UnmanagedCallConv(CallConvs = new[] { typeof(CallConvCdecl) })]
    internal static partial void Char(uint codepoint, [MarshalAs(UnmanagedType.U1)] bool ctrl, [MarshalAs(UnmanagedType.U1)] bool alt);

    [LibraryImport(Dll, EntryPoint = "ipl_repair_amds_elevated")]
    [UnmanagedCallConv(CallConvs = new[] { typeof(CallConvCdecl) })]
    internal static partial int RepairAmdsElevated();

    /// <summary>Runs one JSON command and returns the engine's JSON answer.</summary>
    internal static string RunCommand(string json)
    {
        byte[] utf8 = System.Text.Encoding.UTF8.GetBytes(json + "\0");
        fixed (byte* p = utf8)
        {
            byte* answer = Command(p);
            if (answer == null)
            {
                return "{\"ok\":false,\"error\":\"The engine gave no answer.\"}";
            }
            try
            {
                return Marshal.PtrToStringUTF8((nint)answer) ?? "{}";
            }
            finally
            {
                StringFree(answer);
            }
        }
    }
}
