# QuickVault arayüz yenileme: tasarım belgesi

Tarih: 2026-12-17
Durum: Taslak (kullanıcı onayı bekleniyor)
Dal: `ui-refresh`

## 1. Amaç ve neden

QuickVault çalışıyor, ama arayüz eksik ve çok gri.
Kullanıcının dört şikâyeti var:

1. Panel ilk açılışta bir liste gösteriyor. Kullanıcı bu listeyi istemiyor.
2. Kısayol ipuçları her zaman görünüyor. Kullanıcı ipuçlarını sadece isteyince görmek istiyor.
3. Uygulama çok gri.
4. Bir öğe seçilince ayrıntı hemen görünüyor. Kullanıcı kopyalamayı kendisi istemek, ayrıntıyı da ayrı bir modal ekranda açmak istiyor.

Bu iş arayüzü yeniler.
Görsel dil Bitwarden'dan gelir: mavi vurgu rengi, kart biçimi alanlar, yuvarlak köşeler.
Etkileşim ilkeleri 1Password Quick Access'ten gelir: klavye odaklı, hızlı arama paneli.

**Başarı ölçütü:**
- Panel, eşleşen öğe yoksa sadece bir arama çubuğu olarak açılır.
- Seçili öğenin değeri ancak kullanıcı bir eylem seçince ekrana çıkar ya da panoya gider.
- Bütün eylemler fare olmadan yapılabilir.
- Uygulamanın bütün pencereleri aynı renkleri, köşe yarıçaplarını ve düğme biçimini kullanır.

## 2. Hedefler

1. **Kısa panel:** Panel ilk açılışta sadece arama çubuğunu gösterir. Liste, kullanıcı yazınca çıkar.
2. **Öneriler:** Öndeki uygulama veya site ile eşleşen öğe varsa, çubuğun altında en fazla 3 öneri görünür. Eşleşme yoksa sadece çubuk görünür.
3. **Eylem menüsü (yön A):** Satırda ad, alt başlık, türe göre renkli ikon ve etiketler var. `↩` ana eylemi yapar. `⌘K` ve sağ tık, seçili öğenin bütün eylemlerini bir menüde gösterir.
4. **Ayrıntı modalı:** Ayrıntı kendiliğinden açılmaz. Kullanıcı `⌘I` ile, menüdeki "Show details" ile veya çift tıkla açar. Ayrıntı panelin içinde, listenin yerine açılır. `Esc` listeye döner.
5. **Kısayol sayfası:** Alt bilgi satırı kalkar. `⌘/` veya çubuktaki `?` düğmesi bütün kısayolları bir sayfada gösterir.
6. **Panelde kilit açma:** Bütün hesaplar kilitliyse panel, ayrı pencere yerine kendi içinde kilit açma ekranı gösterir: ana parola alanı ve Touch ID düğmesi.
7. **Boş durumlar:** "Hesap yok", "sonuç yok" ve "kasa kilitli" için ikon, başlık, kısa açıklama ve tek bir düğme.
8. **Renk ve tema:** Bitwarden mavisine dayanan bir renk seti. Açık ve koyu mod. Bütün renkler tek bir yerde tanımlı.
9. **Diğer pencereler:** Giriş penceresi (mavi başlık, adım çubuğu), ayarlar (renkli sekme ikonları, gruplu form), menü çubuğu menüsü (hesap başına renkli durum noktası), büyük yazı penceresi, ana parola istemi ve doldurma onay istemi aynı temayı kullanır.
10. **Uygulama ikonu:** Mavi zemin üzerinde büyüteç ve içinde şimşek (kullanıcının seçimi: B). Menü çubuğu ikonu da aynı çizimden gelen tek renkli bir şablon görüntüdür.

## 3. Hedef dışı

- Arama, sıralama, doldurma ve kopyalama mantığında değişiklik. Sadece hangi değerin ne zaman okunduğu ve ekrana çıktığı değişir (bkz. 7.2).
- Yeni ayarlar. Ayarlar penceresinin içeriği aynı kalır.
- Giriş akışının adımları (sunucu, e-posta, ana parola, iki adımlı giriş, SSO). Sadece görünüşü değişir.
- Plan 4 bulgusu A (site isteminden sonra `focusUnknown`). Bu bir doldurma konusu.
- Yerelleştirme (Türkçe çeviri). Metinler İngilizce kalır.
- Özel yazı tipi. Uygulama sistem yazı tipini (SF Pro) kullanır.

## 4. Kesinlikle olmaması gerekenler

- Bitwarden veya 1Password logosu, ikon dosyası ya da ticari adı uygulamanın görsellerinde. "Bitwarden" adı sadece "Sign in to Bitwarden" gibi hizmeti tanımlayan metinlerde kalır.
- Çözülmüş kasa verisinin diske yazılması. İkon üretimi, önizleme veya ekran görüntüsü araçları da kasa verisini diske yazmaz.
- Kullanıcı istemeden bir parolanın, kart numarasının veya gizli alanın ekranda açık görünmesi.
- Panelin öndeki uygulamanın odağını çalması. Panel `nonactivatingPanel` olarak kalır.
- Klavye ile yapılabilen bir işin yenilemeden sonra sadece fare ile yapılabilir olması.
- Panel açılış hızında gerileme. Mevcut `Perf` ölçümleri aynı sınırlar içinde kalır.

## 5. Kısıtlar

- Swift 6, SwiftUI ve AppKit. macOS 14 ve üstü. XcodeGen (`app/project.yml`).
- Mevcut 295 Swift testi geçer. Yeni akışla çelişen testler yeni davranışa göre değişir. Değişen her test, eski davranışın bilerek değiştiğini gösterir.
- VoiceOver her yeni görünümü okur. Renk tek başına bilgi taşımaz: durum noktalarının yanında metin de var.
- Metin ve zemin arasındaki karşıtlık en az 4.5:1 (WCAG AA). Seçili satırdaki beyaz metin #175DDC üzerinde bu sınırı geçer.
- Sistem ayarı "Reduce motion" açıksa animasyonlar kapanır. "Increase contrast" açıksa kenarlıklar koyulaşır.

## 6. Yaklaşımlar

1. **Mevcut görünümleri yerinde yenilemek (seçilen).** Bir tema dosyası ve bir asset catalog eklenir. `SearchModel` yeni arayüz durumları alır. Mevcut görünüm dosyaları yeniden yazılır. Artı: mevcut testler ve davranış korunur, tek dal. Eksi: `SearchModel` büyür ve bazı testler değişir.
2. **Yeni panel modülü ve bir bayrak.** Eski panel bir bayrakla kalır. Artı: geri dönmek kolay. Eksi: iki panel kodu, iki test seti.
3. **Önce sadece renk ve ikon.** Artı: hızlı, az risk. Eksi: kullanıcının dört isteğinden üçü yapılmaz.

Kullanıcı 1. yolu seçti: istenen bütün değişiklikler tek dalda yapılır ve mevcut testler korunur.

## 7. Tasarım

### 7.1 Tema

Yeni dosya: `app/QuickVault/Theme/Theme.swift`. Bütün renkler, köşe yarıçapları, boşluklar ve gölgeler burada.
Renkler asset catalog'da (`app/QuickVault/Assets.xcassets`), her biri açık ve koyu değerle tanımlı.

| Ad | Açık | Koyu | Kullanım |
|----|------|------|----------|
| `brand` | #175DDC | #5A8DEE | Vurgu, seçili satır, ana düğme |
| `brandDeep` | #0E3781 | #0B2A63 | Başlık alanı degradesinin alt ucu |
| `brandSoft` | #E8F0FD | #1C2B4A | Etiket zemini, odak halkası |
| `surface` | #FFFFFF | #1E2330 | Panel ve pencere zemini |
| `surfaceRaised` | #F5F7FB | #262C3B | Alan kartları, gruplu form |
| `border` | #E6EAF1 | #343B4D | Ayırıcılar, kart kenarları |
| `textPrimary` | #1B1F27 | #E9ECF2 | Ana metin |
| `textSecondary` | #6B7487 | #9AA3B5 | Alt başlık, açıklama |
| `success` | #0E9F6E | #34C38F | Açık hesap noktası, kart ikonu |
| `warning` | #E08A00 | #F5A524 | Kilitli hesap noktası, not ikonu |
| `danger` | #D93F3F | #F06A6A | Hata metni, TOTP son 5 saniye |

Öğe türü ikon zeminleri: giriş `brand`, kart `success`, güvenli not `warning`, kimlik #7C3AED, SSH anahtarı #475569, diğer #64748B.
İkonun içinde beyaz bir SF Symbol var (mevcut `ItemKind.symbolName`).

Ölçüler (benim kararım):
- Köşe yarıçapı: panel 14, kart ve satır 8, düğme 7, etiket tam yuvarlak.
- Boşluk ölçeği: 4, 6, 8, 10, 12, 16, 20, 24.
- Yazı: sistem yazı tipi. Arama metni 20 pt, satır adı 13 pt yarı kalın, alt başlık 11.5 pt, bölüm başlığı 11 pt yarı kalın büyük harf `brand` renginde.
- Panel gölgesi: mavi tonlu, yumuşak. Pencere kenarında 1 px `brand` %18 saydam çizgi.

### 7.2 Arama paneli

Genişlik 640 pt (benim kararım). Boy içeriğe göre değişir.

**Durumlar ve boylar:**

| Durum | Gösterilen | Boy |
|-------|------------|-----|
| Sorgu boş, öneri yok | Sadece çubuk | ~56 pt |
| Sorgu boş, öneri var | Çubuk, "Suggested" başlığı, en fazla 3 satır | çubuk + satırlar |
| Sorgu var | Çubuk ve sonuç listesi | en fazla 8 satır görünür, gerisi kaydırılır |
| Sorgu var, sonuç yok | Çubuk ve "No items match …" boş durumu | sabit |
| Ayrıntı açık | Üstte "← Öğe adı" geri satırı ve alan kartları | sabit, liste boyu kadar |
| Kısayol sayfası | Çubuk ve iki sütunlu kısayol listesi | sabit |
| Hesap yok | Boş durum: ikon, başlık, "Sign in" düğmesi | sabit |
| Bütün hesaplar kilitli | Kilit açma ekranı | sabit |

Panelin üst kenarı ekranda aynı yerde kalır (`topOffsetFraction`). Boy değişince panel aşağı doğru uzar veya kısalır.
"Reduce motion" kapalıysa boy değişimi kısa bir animasyonla olur (yaklaşık 0.15 s).

**Arama çubuğu:** solda mavi kare içinde büyüteç, ortada arama alanı ("Search vault"), sağda:
- bazı hesaplar kilitliyse bir kilit etiketi ("2 locked"). Tıklanınca veya `⌘U` ile kilit açma ekranı açılır.
- `?` düğmesi: kısayol sayfasını açar.

**Sonuç satırı:** 28 pt renkli tür ikonu, ad, alt başlık (kullanıcı adı, kart sonu vb.), gerekirse hesap etiketi, "Suggested" etiketi, TOTP ve yeniden istem işaretleri.
Seçili satır `brand` zeminli ve beyaz metinlidir. Seçili satırın sağında ana eylemin ipucu görünür: "↩ Copy password", doldurma modunda "↩ Fill".
Sadece seçili satırda tek bir ipucu var. Bu ipucu, kısayolları öğretmenin tek sürekli yoludur.

**Değerlerin gösterimi:** Liste satırında sadece ad ve alt başlık var. Alt başlık bugün de listede görünen bilgidir (kullanıcı adı, kart son dört hanesi). Parola, kod ve gizli alanlar listede hiç görünmez.

**Değerlerin okunması (benim kararım):** Bugün bir satır seçilince model öğeyi yükler, düz alanları okur (`loadPlainValues`, `vault.reveal(purpose: .display)`) ve TOTP kodunu her saniye okur (`reloadTOTP`).
Yeni akışta seçim sadece öğenin alan listesini (`vault.item`) yükler. Bu liste `↩` ipucu ve eylem menüsü için gerekli.
Düz değerler ve TOTP kodu, sadece ayrıntı açıkken okunur. Ayrıntı kapanınca değerler bellekten silinir (`clearValues`) ve TOTP zamanlayıcısı durur.
Kopyalama eylemleri bugünkü gibi değeri o anda kasadan okur (`onCopy`). Neden: kullanıcı değerlerin doğrudan gösterilmesini istemiyor. Gerekmeyen gizli değerler bellekte tutulmaz ve her seçimde daha az iş yapılır.

**Eylem menüsü (`⌘K`, sağ tık):** Panelin içinde, seçili satırın yanında açılan bir liste. Öğenin türüne göre eylemler:

| Eylem | Kısayol | Koşul |
|-------|---------|-------|
| Fill | `↩` | doldurma modu, giriş öğesi |
| Fill and submit | `⌘↩` | doldurma modu, giriş öğesi |
| Fill code | `⌥↩` | doldurma modu, TOTP var |
| Copy password / number | `↩` (doldurma modu dışında) | `defaultCopyField` var: giriş öğesinde parola (yoksa kullanıcı adı), kartta numara |
| Copy main value | `⌘C` | kopyalanabilir ana alan var (`primaryField`: parola, kart numarası, not metni, SSH özel anahtarı) |
| Copy username | `⇧⌘C` | kullanıcı adı var |
| Copy code | `⌥⌘C` | TOTP var |
| Show details | `⌘I` | her zaman |
| Show in large type | `⌘L` | ana alan var |
| Open website | `⌘O` | URI var |

Menüde `↑↓` gezinir, `↩` seçer, `Esc` menüyü kapatır. Menü açıkken yazılan harf menüyü kapatır ve aramaya gider.
Bu kısayolların hepsi bugün de çalışır. Yeni kısayollar: `⌘K`, `⌘I`, `⌘/`, `⌘U`.

**`↩` ve eski tuşlar (benim kararlarım):**
- `↩`, bugünkü `defaultCopyField` kuralını korur. Giriş öğesi ve kart dışındaki türlerde (not, SSH anahtarı, kimlik, diğer) kopyalanacak varsayılan alan yok. Bu türlerde `↩` ayrıntıyı açar. Satır ipucu "↩ Show details" olur. Böylece tek bir `↩` bir SSH özel anahtarını kopyalamaz.
- `→` ayrıntıyı açmanın ikinci yolu olarak kalır (arama alanında imleç metnin sonundayken, bugünkü gibi). `←` ayrıntıdan listeye döner.
- Listede `⌘L` ana alanı büyük yazıyla gösterir (bugünkü gibi). Bu, kullanıcının açıkça istediği bir eylem.
- Listede `⌘R` ayrıntıyı açar ve ana alanı gösterir. Liste satırında hiçbir değer açılmaz.

**Ayrıntı modalı:** Listenin yerini alır. Üstte geri satırı ("← GitHub", tıklanır), sonra başlık (büyük tür ikonu, ad, alt başlık, hesap), sonra alanlar.
Her alan bir kart: üstte küçük büyük harf etiket, altta değer. Gizli değerler maskeli (`SearchModel.mask`). TOTP kartında kod ve kalan süreyi gösteren dairesel bir gösterge var.
`↑↓` alanlar arasında gezinir. `↩` ve `⌘C` seçili alanı kopyalar. `⌘R` seçili alanı gösterir veya gizler. `⌘L` büyük yazı. `Esc` veya `←` listeye döner.
Mevcut kurallar aynı kalır: kuruluşun gizlediği parola "Hidden by your organization" yazar ve kopyalanmaz. Yeniden istemli öğe, değeri göstermeden önce ana parolayı ister.

**Kısayol sayfası (`⌘/` veya `?` düğmesi):** Listenin yerini alır. İki sütunda kısayol ve açıklama. `Esc` veya yazmaya başlamak sayfayı kapatır.
Not: `?` ve Space tuşları arama alanına karakter yazar. Bu yüzden kısayol sayfası `⌘/` ile, ayrıntı `⌘I` ile açılır. Taslaklardaki `?` ve Space ipuçları bu nedenle değişti.

**Bildirim (notice):** Mevcut kısa bildirim ("Copied password" vb.) panelin altında küçük bir kapsül olarak görünür. Kopyalama sonrası satırın sağındaki ipucu kısa bir süre "✓ Copied" olur (mikro etkileşim).

### 7.3 Panelde kilit açma

Bütün hesaplar kilitliyse (`PanelState.allLocked`) panel kilit açma ekranını gösterir:
büyük kilit ikonu, "Vault is locked" başlığı, hesap satırı (renkli nokta, e-posta, sunucu), birden çok hesap varsa hesap seçici,
sonra mevcut yönteme göre "Unlock with Touch ID" düğmesi veya ana parola alanı, ve "Use master password" / "Use Touch ID" bağlantısı.

Bu ekran mevcut `UnlockModel` ile çalışır. Kilit açma mantığı değişmez.
Hata ve "Remove and add again" durumları da bu ekranda görünür.
Kilit açılınca panel arama durumuna döner ve odak arama alanına gelir.

Bazı hesaplar açık, bazıları kilitliyse panel arar. Çubuktaki kilit etiketi (`⌘U`) aynı ekranı açar. `Esc` aramaya döner.

Menü çubuğundaki "Unlock" ve diğer yerlerden gelen kilit açma istekleri bugünkü `UnlockWindow` ile çalışmaya devam eder (benim kararım: ayrı pencere silinmez, yeni temayla yenilenir). Bu, panel kapalıyken kilit açmayı korur.

### 7.4 Giriş penceresi

Üstte `brand` → `brandDeep` degradeli bir başlık alanı: uygulama ikonu, adımın başlığı ("Sign in to Bitwarden"), "Step N of M" ve adım çubuğu.
Altında form. Sunucu seçimi üç parçalı düğme (bitwarden.com, bitwarden.eu, Self-hosted). Ana düğme `brand` renkli, sağ altta.
Adımlar ve alanlar `LoginModel`'de aynı kalır. Adım sayısı `LoginModel`'in mevcut adımlarından türetilir.

### 7.5 Ayarlar penceresi

Üç sekme kalır: General, Security, Accounts. Sekme ikonları renkli kare içinde (gri, mavi, mor).
İçerik `Form` ve `.formStyle(.grouped)` ile gruplu kartlarda. Anahtarlar ve seçiciler `brand` vurgu rengini kullanır.
Accounts sekmesinde her hesap satırında renkli durum noktası ve metin ("Unlocked" / "Locked") var.

### 7.6 Menü çubuğu menüsü

`NSMenu` kalır. Sıra: "Search Vault" (genel kısayol gösterilir), ayırıcı, "Accounts" başlığı, hesap satırları (renkli nokta ve durum metni), "Add Account…", ayırıcı, "Sync Now", "Lock All", ayırıcı, "Settings…", "Check for Updates…", "Quit QuickVault".
Son eşitleme zamanı ("synced 2 min ago") sadece uygulama durumunda bu bilgi varsa gösterilir. Yoksa bu satır eklenmez (benim kararım: yeni durum alanı eklemek bu işin dışında).
Menü çubuğu ikonu, uygulama ikonundaki büyüteç ve şimşek çiziminin şablon (template) sürümüdür. Kilitli ve açık durumlar mevcut ayrımı korur.

### 7.7 Diğer pencereler

Büyük yazı penceresi, ana parola istemi (`RepromptPrompt`) ve doldurma onay istemi (`FillConfirmPrompt`): aynı renkler, köşe yarıçapı ve düğme biçimi. Davranış değişmez.

### 7.8 Uygulama ikonu

Mavi degrade (#2F6FE4 → #0E3781) yuvarlak kare, beyaz büyüteç ve içinde şimşek.
Kaynak çizim bir SVG veya kod olarak repoda durur. macOS ikon boyutları (16 ile 1024 pt arası, 1x ve 2x) bir betikle üretilir ve `AppIcon` setine konur.
`app/project.yml` asset catalog'u kaynaklara ekler ve `ASSETCATALOG_COMPILER_APPICON_NAME` ayarını yapar.

## 8. Kullanıcının kararları

1. Panel ilk açılışta liste göstermez.
2. Kısayollar sadece istenince görünür.
3. Gri yerine Bitwarden mavisi ve renkli tür ikonları.
4. Seçmek değeri göstermez. Kopyalama bir eylemdir. Ayrıntı ayrı bir modal ekranda açılır.
5. Eylemler için yön A: `↩` ana eylem, `⌘K` eylem menüsü.
6. Eşleşen öğe varsa en fazla 3 öneri, yoksa sadece çubuk.
7. Uygulama ikonu B: büyüteç ve şimşek.
8. Yapım yolu 1: mevcut görünümleri yerinde yenilemek.

## 9. Benim kararlarım (düzeltilebilir)

1. Kilit açma, bütün hesaplar kilitliyse panelin içinde olur. Ayrı `UnlockWindow` panel dışındaki istekler için kalır.
2. Ayrıntı `⌘I` ile, kısayol sayfası `⌘/` ile açılır (`?` ve Space arama alanına yazar).
3. Panel genişliği 640 pt. Liste en fazla 8 satır gösterir.
4. Sistem yazı tipi (SF Pro). Bitwarden'ın web yazı tipi kullanılmaz.
5. Koyu mod sistemle birlikte değişir. Ayrı bir ayar yok.
6. Menüdeki son eşitleme zamanı, bilgi zaten varsa gösterilir.
7. Mevcut kısayolların hepsi aynı kalır. Yeni kısayollar: `⌘K`, `⌘I`, `⌘/`, `⌘U`.
8. `↩` bugünkü `defaultCopyField` kuralını korur. Diğer türlerde `↩` ayrıntıyı açar. `→` de ayrıntıyı açar. Listede `⌘R` ayrıntıyı açıp ana alanı gösterir.
9. Düz değerler ve TOTP kodu sadece ayrıntı açıkken okunur. Seçim sadece alan listesini yükler.

## 10. Geliştiriciye bırakılanlar

- Panel boyunun hangi yolla değiştiği (`NSPanel.setFrame` ve SwiftUI boy ölçümü vb.), üst kenar sabit kalmak şartıyla.
- Eylem menüsünün SwiftUI içinde mi yoksa `NSMenu` ile mi çizildiği. Klavye ile tam kullanım ve VoiceOver şartı.
- İkon PNG dosyalarını üreten araç. Repoya giren araç, ek bir kurulum gerektirmemeli (tercihen Swift veya `sips`/`iconutil`).
- Mevcut testlerin hangilerinin yeni akışa göre değiştiği. Her değişen test, değişikliğin nedenini bir satırla açıklar.
- Ekran görüntüsü kontrolü için test kasası: Vaultwarden betikleri (`scripts/vaultwarden-up.sh`) ve sahte veriler. Gerçek kullanıcı kasası kullanılmaz.
