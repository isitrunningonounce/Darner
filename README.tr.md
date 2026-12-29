# Darner

[English](README.md) | **Türkçe**

Darner, sizin sağladığınız dosyalardan, kendi bilgisayarınızda bir Xbox Series oyunundan Windows programı üretir: oyunun kendi x86-64 kodu ve gölgelendiricileri PC sürümlerine dönüşür, konsol sisteminin yaptığı işleri ise Windows ve Darner üstlenir.

**Bu depoda hiçbir oyun dosyası, kodu veya varlığı bulunmaz.** Darner bağımsız bir uyumluluk aracıdır. Hiçbir oyun yayıncısı veya geliştiricisiyle bağlantılı değildir; onlar tarafından onaylanmaz veya desteklenmez. Oyun adları ve diğer markalar, kullanıldıklarında uyumluluk hedeflerini veya üçüncü taraf projeleri belirtir; tüm haklar sahiplerine aittir. Desteklenen her oyunun yasal yollardan edinilmiş kendi kopyanıza ihtiyacınız vardır. Darner oyun içeriğine erişim sağlamaz ve buna yetki vermez.

> **`base-next` dalı:** Darner'ın yeni temeli üzerindeki hâli. Henüz hazırlanıyor ve yayımlanmış bir sürümü yok. Sürümler ve oyuncu desteği, geçiş yapılana kadar `main` dalında kalır. Henüz taşınacak özellikler için [CARRY.md](CARRY.md), geçiş öncesi kontroller için [PARITY.md](PARITY.md) dosyasına bakın.

- Yardım ve hata bildirimi: Darner Fluxer sunucusu ve deponun issue bölümü (`darner zip-logs` çıktısını ekleyin).

## Belgeler

Bağlantıdaki belgeler İngilizcedir.

| Kılavuz | Kapsamı |
|---|---|
| [Kurulum ve kayıt taşıma](docs/setup-and-quickstart.md) | Klasör düzeni, `nv-profile`, `series-s` / `series-x`, dizüstü GPU seçimi, kayıt aktarımı |
| [Sorun giderme](docs/troubleshooting-and-crashes.md) | Çıkış kodları ve çökme ofsetleri |
| [Kontroller ve giriş](docs/controls-and-input.md) | Fare ve klavye, DualSense, `controls.ini`, `mods\` |
| [Başarımlar](docs/achievements.md) | Açılma bildirimleri, duraklatma menüsündeki Başarımlar ve Darner menüsü girişleri, kaydedilen ilerleme |
| [SSS](docs/faq.md) | Sık sorulan sorular |
| [Anahtarlar](docs/environment-variables.md) | Tüm `darner.exe` komutları ve `DARNER_*` anahtarları |

## Klasörler

- Kayıtlar ve ayarlar: `%LOCALAPPDATA%\darner\data` (önceki Darner sürümleriyle aynı yer, böylece kayıtlar korunur).
- Önbellekler: `%LOCALAPPDATA%\darner\cache-next`. `cache` değildir, çünkü önceki Darner sürümleri orada başka biçimler saklar.

## Kaynaktan derleme

Gereksinimler: Windows 10/11 x64, rustup ile Rust (`rust-toolchain.toml` dosyasında belirtilen sürümü kullanır), Visual Studio 2022 C++ Build Tools ve Windows 10/11 SDK (`dxc.exe`).

`darner.exe`, oyunun Windows programını içinde taşır; bu programın `native/` altında kendi çalışma alanı vardır. Bu yüzden önce o derlenir, `DARNER_NATIVE_DIR` de yerini gösterir:

```powershell
cd native
cargo build --release --locked -p darner-native --target x86_64-pc-windows-msvc
cd ..
$env:DARNER_NATIVE_DIR = "$PWD\native\target\x86_64-pc-windows-msvc\release"
cargo build --release --locked -p darner
# Ardından target\release\darner.exe dosyasını bulunduğu yerde çalıştırın ya da oynadığınız yayın darner.exe dosyasının yanına kopyalayın
```

`DARNER_NATIVE_DIR` olmadan da derleme tamamlanır, ancak o `darner.exe` oyunu başlatamaz: "was made without the game's Windows program" (oyunun Windows programı olmadan derlendi) der. Değişken yalnızca o PowerShell penceresinde geçerlidir. Testler (`cargo test --workspace`, hem burada hem `native/` içinde) kod değişiklikleri içindir; derleme için gerekmez.

### Kaynak derlemesini yerinde çalıştırma

Yukarıdaki adımlar `target\release\darner.exe` dosyasını üretir. Size ait `D3D12\`, `dlss\` ve `fsr\` klasörleri `%LOCALAPPDATA%\darner` içinde değil, `darner.exe` dosyasının yanında geçerlidir; `darner get-dlss` ve `darner get-fsr` komutlarının indirdikleri de oraya gider (`nvidia-sdk\`, `amd-fidelityfx\`) ve orada bulunur. Diğer çalışma zamanı dosyaları, bu depoda yer almayan, yeniden dağıtılabilir SDK dosyalarıdır. Sürümler tek bir `darner.exe` dosyasından oluşur (`bin\` klasörlü bir paket yoktur): yayın exe dosyası D3D12 çalışma zamanını içinde taşır ve ilk açılışta yanındaki `D3D12\` klasörüne yazar; NVIDIA ve AMD dosyaları eksikse bunları indirmeyi önerir (`darner get-dlss`, `darner get-fsr`). Kaynak derlemesine bunların hepsini vermenin en kolay yolu, yayın `darner.exe` dosyasını bir klasörde bir kez çalıştırıp ardından kaynak derlemesinin `darner.exe` dosyasını o klasöre koymaktır. `target\release\darner.exe` dosyasını derlendiği yerde çalıştırmak için her parçayı ayrı ayrı sağlayın:

| Çalışma zamanı parçası | `darner.exe` nereye bakar | `target\release\darner.exe` için |
|---|---|---|
| Agility SDK (D3D12 çalışma zamanı) | `darner.exe` yanındaki `D3D12\D3D12Core.dll` | Yayın `darner.exe` dosyasının yanına yazdığı `D3D12\` klasörünü `target\release\D3D12\` konumuna kopyalayın ya da [`Microsoft.Direct3D.D3D12` 1.620.2](https://www.nuget.org/packages/Microsoft.Direct3D.D3D12/1.620.2) NuGet paketinin `build\native\bin\x64\` klasöründen `D3D12Core.dll` ve `d3d12SDKLayers.dll` dosyalarını alın (`apps/darner/src/agility.rs` bu sürümü ister). Bu dosyalar olmadan darner, Windows'un kendi D3D12 çalışma zamanında çalışır ve günlüğe `D3D12 runtime: asking Windows for SDK version ... (no D3D12\D3D12Core.dll beside darner.exe)` yazar; bayt ofsetli arabellek görünümleri kapanır ve DLSS 5 reddedilir (F1, D3D12 klasörünün eksik olduğunu söyler). |
| DLSS | `DARNER_DLSS_PATH`, yoksa `darner.exe` yanındaki `dlss\` | `darner get-dlss` komutunu çalıştırın (NVIDIA'nın dosyalarını indirir) ya da elinizdeki `dlss\` klasörünü `target\release\dlss\` konumuna kopyalayın veya `DARNER_DLSS_PATH` değişkenini ona ayarlayın. `DARNER_RR=1` (Ray Reconstruction) için `nvngx_dlssd.dll` dosyasını aynı klasörde tutun (`darner get-dlss` indirir); `DARNER_RR=1` ayarının oyunun yansıma gürültü gidericilerini açılışta devre dışı bıraktığını, bu yüzden DLSS Super Resolution'a geri düşen her karede yansımaların gürültülü kaldığını unutmayın. |
| FSR | `DARNER_FSR_PATH`, yoksa `darner.exe` yanındaki `fsr\` | `darner get-fsr` komutunu çalıştırın (AMD'nin dosyalarını indirir) ya da elinizdeki `fsr\` klasörünü `target\release\fsr\` konumuna kopyalayın veya `DARNER_FSR_PATH` değişkenini ona ayarlayın. İkisi de yoksa FSR kullanılamaz. |
| SDL3 (kumandalar, isteğe bağlı) | `DARNER_SDL_PATH` klasörü, yoksa `darner.exe` yanındaki `SDL3.dll` | Yayın exe dosyasında yoktur. İsterseniz (Switch Pro, 8BitDo ve genel kumandalar), [controls-and-input.md §3](docs/controls-and-input.md#3-other-controllers-via-sdl3-switch-pro-8bitdo-generic-bluetoothusb-pads) bölümünde anlatıldığı gibi resmî bir SDL 3.4.x veya daha yeni Windows x64 sürümünden `SDL3.dll` dosyasını alın. `target\release\` içine koyun ya da `DARNER_SDL_PATH` değişkenini klasörüne ayarlayın. SDL üzerinden okunan bir DualSense'te uyarlanabilir tetikler ve ışık çubuğu efektleri çalışmaz. Bu dosya olmadan darner'ın kendi arka ucu XInput kumandalarını ve HID üzerinden DualSense / DualShock 4 kumandalarını okur. Varsayılan olarak PlayStation kumandalarını yalnızca hiçbir XInput kumandası bağlı değilken okur. `DARNER_DUALSENSE=1` her iki türü de okur, `DARNER_DUALSENSE=0` hiçbir PlayStation kumandasını okumaz. |

`darner.exe`, Visual C++ çalışma zamanına dinamik olarak bağlanır (`MSVCP140.dll` ve `VCRUNTIME140.dll` dosyalarını içe aktarır). [Visual C++ 2015-2022 x64 Redistributable](https://aka.ms/vs/17/release/vc_redist.x64.exe) kurulu olmayan bir bilgisayara kopyalandığında başlamaz; bu yüzden önce onu kurun.

DLSS veya FSR klasörü yoksa oyunun ölçekleyicisine hiçbir şey yanıt vermez ve oyunun kendi yolu çalışır; NVIDIA'da `series-s` ile bu yol 3D sahneyi siyah bırakabilir (#81). Kaynak derlemesinde siyah görüntü bildirmeden önce darner'a `dlss\` klasörünü verin (ya da `DARNER_UPSCALER=dlss` ile `DARNER_DLSS_PATH` kullanın).

Depo kök dizininden, PowerShell'de başlatma örneği:

```powershell
$env:DARNER_DLSS_PATH = 'C:\path\to\dlss'      # nvngx_dlss.dll dosyasını içeren klasör
$env:DARNER_UPSCALER  = 'dlss'
& .\target\release\darner.exe run "C:\path\to\game_scarlett_master.exe" --execute --console series-s
```

PR kuralları için [CONTRIBUTING.md](CONTRIBUTING.md) dosyasına bakın.

## Lisans ve emeği geçenler

Darner, **GPL-3.0-or-later** lisansıyla yayımlanır ([LICENSE](LICENSE) dosyasına bakın). Kaynakları ve üst projeleri [NOTICE.md](NOTICE.md) dosyasında, yardım eden herkes ise [CREDITS.md](CREDITS.md) dosyasında anılır.
