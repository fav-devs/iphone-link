using System.Runtime.InteropServices;
using Microsoft.UI.Xaml.Controls;
using WinRT;

namespace IPhoneLink.Core;

/// <summary>
/// Shows the engine's video swap chain in a SwapChainPanel, sharp at any
/// display scale: the swap chain is the panel's size in pixels, and its
/// matrix transform undoes the panel's scale.
/// </summary>
internal static unsafe class SwapChainBridge
{
    // ISwapChainPanelNative (microsoft.ui.xaml.media.dxinterop.h).
    private static readonly Guid IidSwapChainPanelNative = new("63aad0b8-7c24-40ff-85a8-640d944cc325");
    // IDXGISwapChain2.
    private static readonly Guid IidSwapChain2 = new("a8be2ac4-199f-4946-b331-79599fb98de7");

    /// <summary>Gives the panel the swap chain; false if either is missing.</summary>
    public static bool Attach(SwapChainPanel panel, nint swapChain)
    {
        if (swapChain == 0)
        {
            return false;
        }
        nint unknown = ((IWinRTObject)panel).NativeObject.ThisPtr;
        Guid iid = IidSwapChainPanelNative;
        if (Marshal.QueryInterface(unknown, in iid, out nint native) != 0 || native == 0)
        {
            return false;
        }
        try
        {
            // ISwapChainPanelNative::SetSwapChain is the first method after IUnknown.
            var setSwapChain = (delegate* unmanaged[Stdcall]<nint, nint, int>)(*(*(void***)native + 3));
            return setSwapChain(native, swapChain) >= 0;
        }
        finally
        {
            Marshal.Release(native);
        }
    }

    /// <summary>Scales the swap chain by 1/scale so its pixels map to the screen's.</summary>
    public static void SetInverseScale(nint swapChain, float scaleX, float scaleY)
    {
        if (swapChain == 0 || scaleX <= 0 || scaleY <= 0)
        {
            return;
        }
        Guid iid = IidSwapChain2;
        if (Marshal.QueryInterface(swapChain, in iid, out nint sc2) != 0 || sc2 == 0)
        {
            return;
        }
        try
        {
            // DXGI_MATRIX_3X2_F: _11 _12 _21 _22 _31 _32.
            float* m = stackalloc float[6] { 1f / scaleX, 0f, 0f, 1f / scaleY, 0f, 0f };
            // IDXGISwapChain2::SetMatrixTransform is vtable slot 34.
            var setMatrix = (delegate* unmanaged[Stdcall]<nint, float*, int>)(*(*(void***)sc2 + 34));
            _ = setMatrix(sc2, m);
        }
        finally
        {
            Marshal.Release(sc2);
        }
    }
}
