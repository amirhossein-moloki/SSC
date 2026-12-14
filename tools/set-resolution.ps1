param([int]$Width = 1600, [int]$Height = 900)
# Switch the primary display to Width x Height keeping current refresh/bpp.
# EnumDisplaySettings is blocked in this environment, so only the size fields
# are set; CDS_TEST first so a bad mode never gets applied.
Add-Type @"
using System;
using System.Runtime.InteropServices;
public class SscDisp {
  [StructLayout(LayoutKind.Sequential, CharSet = CharSet.Unicode)]
  public struct DEVMODE {
    [MarshalAs(UnmanagedType.ByValTStr, SizeConst = 32)] public string dmDeviceName;
    public ushort dmSpecVersion, dmDriverVersion, dmSize, dmDriverExtra;
    public uint dmFields;
    public int dmPositionX, dmPositionY;
    public uint dmDisplayOrientation, dmDisplayFixedOutput;
    public short dmColor, dmDuplex, dmYResolution, dmTTOption, dmCollate;
    [MarshalAs(UnmanagedType.ByValTStr, SizeConst = 32)] public string dmFormName;
    public ushort dmLogPixels;
    public uint dmBitsPerPel, dmPelsWidth, dmPelsHeight, dmDisplayFlags, dmDisplayFrequency;
    public uint dmICMMethod, dmICMIntent, dmMediaType, dmDitherType, dmReserved1, dmReserved2;
    public uint dmPanningWidth, dmPanningHeight;
  }
  [DllImport("user32.dll", CharSet = CharSet.Unicode)]
  public static extern int ChangeDisplaySettingsW(ref DEVMODE dm, uint flags);
}
"@
# DM_PELSWIDTH | DM_PELSHEIGHT; CDS_TEST = 0x2, CDS_UPDATEREGISTRY = 0x1
$dm = New-Object SscDisp+DEVMODE
$dm.dmSize = [uint16][Runtime.InteropServices.Marshal]::SizeOf($dm)
$dm.dmSpecVersion = 0x0401
$dm.dmDriverVersion = 0x0401
$dm.dmDeviceName = ""
$dm.dmFields = 0x180000
$dm.dmPelsWidth = [uint32]$Width
$dm.dmPelsHeight = [uint32]$Height
$test = [SscDisp]::ChangeDisplaySettingsW([ref]$dm, 0x2)
if ($test -ne 0) { Write-Output "mode ${Width}x${Height} rejected (test=$test)"; exit 1 }
$apply = [SscDisp]::ChangeDisplaySettingsW([ref]$dm, 0x1)
Add-Type -AssemblyName System.Windows.Forms
$b = [System.Windows.Forms.Screen]::PrimaryScreen.Bounds
Write-Output ("apply=$apply now={0}x{1}" -f $b.Width, $b.Height)
