# Read before using an edited image

## Unsigned images and loaders

Edited images keep the original cryptographic signature, which no longer matches. **Do not
flash them with nvflash.** Load them through a firmware override method that accepts
unsigned images. On Linux, the open
[NVIDIA Linux VBIOS Vix Loader](https://github.com/Panchovix/nvidia-linux-vbios-vix-loader)
loads them at boot; on Windows, the open
[NVIDIA Windows VBIOS Vix Loader](https://github.com/Panchovix/nvidia-windows-vbios-vix-loader)
loads them through the driver's registry override.

Ada and Ampere GPUs read at most 512 KiB of the image, so they need a relocated payload:
saving an edited Ada or Ampere copy in the editor window also saves it as
`<name>-loader.bin`. From the command line:
`nvbios normalize edited.rom payload.bin --representation ada-relocated-v2` (Ada, laptops
included: their tables go into the unused FWSEC_DBG firmware slot) or
`--representation ampere-relocated-v1` (Ampere GA102–GA107). Both are experimental; so
far they have been loaded on an RTX 4090 and an RTX A2000, and an Ada laptop payload with
the same layout on an RTX 4070 Laptop GPU through another override tool.

Turing payloads fit without relocation: saving an edited Turing copy saves
`<name>-loader.bin` (load it first) and `<name>-loader-e0end.bin`
(`--representation turing-e0-end-v1`, to try if the first does not apply the edit); both
have loaded on an RTX 2080 Ti through the Windows loader.

## Responsibility and risk

**YOU ARE SOLELY RESPONSIBLE FOR WHAT YOU DO WITH THIS SOFTWARE.** Every modification you
make, and any damage, malfunction, data loss or other harm to your hardware, your system
or anything else that results from using this software or the images it produces, is
entirely your own responsibility. The same applies to anything derived from the software
or its output, such as edited images, files, tools or other works, whoever makes, shares
or uses them. The author accepts no responsibility or liability of any kind for any of it.
If you do not accept this, do not use the software.

## Experimental fields and recognized images

Fields marked *experimental* have not been tested on hardware on that GPU family, or only
in part (their notes say what ran). A field without the mark was tested on some cards of
the family (named in its notes), not on every card. Raising power, current or voltage
limits can damage hardware.

Recognized images: GB20x object-directory v3 (GB202, GB203, GB205, GB206, GB207). Ada
(AD10x), Ampere (GA10x) and Turing (TU10x/TU11x) images are supported with the same
restriction as any other image: they can be inspected, and only the fields validated for
them can be edited.

## Laptops

### RTX 50 (Blackwell)

RTX 50 laptop images with the notebook layout (among the reviewed ROMs the RTX 5050, 5080
and 5090 Laptop GPU) are recognized by their tables, not by the device ID, so another RTX
50 laptop image that shares that layout gets the same power fields. The output current
limits are recognized by their rows the same way: NVVDD and MSVDD on the RTX 5080 and
5090 Laptop GPU, NVVDD alone on the single-rail RTX 5050 Laptop GPU. They are not tested
on a laptop, the laptop's VRM was sized for the stock current, and raising them alone may
not raise the power.

On a laptop, Dynamic Boost (the NVIDIA platform framework on Windows, nvidia-powerd on
Linux) requests the running power limit at runtime, and the power ceiling in the image
only caps it. Monitoring tools show the stored ceiling, so raising **Board power ceiling**
alone usually does not raise the running limit. On these laptops **Notebook base TGP**
(under **Show advanced XOC-style fields**) edits a stored value. On one RTX 5090 Laptop
GPU it acted as the base Dynamic Boost adds its boost to: the ceiling alone, or with only
one of **Boot default board power** and **Notebook base TGP**, left the GPU at about
175 W, while all three raised together (190, 110 and 165 W, from 175, 95 and 150 W) took
it to about 185 W. To raise the running limit, raise the three together, the boot default
by as many watts as you raise the base TGP, and keep the base TGP at or below the ceiling,
which stays the cap. The RTX 5080 Laptop GPU and other laptops are not tested. The
laptop's VRM, cooling and power adapter were sized for the stock limit, and a battery that
drains while plugged in under full CPU and GPU load means the adapter falls short. The
fans belong to the laptop, not to the image.

### RTX 40 and RTX Ada

On some RTX 40 and RTX Ada laptop ROMs the advanced **Notebook base TGP** field is
experimental. It requires the reviewed 91-byte policy layout and stays between the boot
default and the ceiling when edited. The Windows loader verified a ceiling-only edit on
one RTX 4090 Laptop. Changing the base itself has not been tested on Ada.

### RTX 30 (Ampere)

On one RTX 3050 6GB Laptop GPU (Ampere, on Windows) a lowered power ceiling applied, and
raising the boot default together with the ceiling let it draw above its stock limit; on
one RTX 3050 Ti Laptop GPU the same change gained only a few watts. Its ROM stores a low
NVVDD output current limit (45 A, where an 80 W ROM of the same GPU stores 90 A), the
likely cause, though not proven. **NVVDD output current limit ceiling** and **NVVDD output
current limit, rated** (experimental, under **Show advanced XOC-style fields**) edit it;
the limit likely protects the core VRM, which was sized for the stock value.

### Runtime power limit (Turing, Ampere and RTX 50)

On Turing, Ampere and RTX 50 laptops, **Expose runtime power limit** (experimental on
Ampere and RTX 50, under **Show advanced XOC-style fields**) fills in the TGP entry that
laptop images leave empty, so current drivers accept power limit changes from
`nvidia-smi -pl` and MSI Afterburner, as drivers up to R525 did by themselves on Turing
and Ampere laptops. On one RTX 2070 Laptop GPU on Windows the Afterburner slider then
worked, with the limits at stock; other Turing laptops and the Ampere and RTX 50 laptops
are not tested yet. The slider's 100 % is **Boot default board power** and its top is
**Board power ceiling**, so to allow more, raise only the ceiling; nothing above the stock
limit has been tried yet. While Dynamic Boost or the laptop's own power mode holds a
request, it overrides the slider, and a raised ceiling may let it go above the stock limit
by itself.
