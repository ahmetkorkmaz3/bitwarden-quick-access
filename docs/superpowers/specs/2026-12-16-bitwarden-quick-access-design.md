# Bitwarden için Quick Access: tasarım belgesi

Tarih: 2026-12-16
Durum: Onaylandı (2026-12-16)
Çalışma adı: **QuickVault** (benim kararım, değişebilir)

## 1. Amaç ve neden

Bitwarden kullanıcıları için macOS'ta 1Password Quick Access ile aynı işi yapan bir uygulama.
Kullanıcı bir kısayol ile her yerden küçük bir arama penceresi açar.
Kasada arama yapar, login öğesini bulur, kopyalar veya aktif uygulamaya doldurur.

**Neden:** Bitwarden masaüstü uygulamasında bu özellik yok.
Raycast eklentisi bu işi yapar, ama herkes Raycast kullanmaz.
Bu uygulama Raycast olmadan çalışır. Herkese açık, açık kaynak bir üründür.

**Başarı ölçütü:** Kullanıcı 1Password Quick Access ile yaptığı her işi bu uygulama ile yapar.
Açılış ve arama en az 1Password kadar hızlıdır.
Uygulama yanlış yere şifre yazmaz ve kasa verisini bozmaz.

## 2. Hedefler

Kullanıcının istediği: 1Password Quick Access'in yapabildiği her şey, yüksek hız, en iyi kullanıcı deneyimi, güvenilir çalışma.

Özellik listesi (1Password Quick Access referans alındı):

1. **Genel kısayol:** Varsayılan `Cmd+Shift+Space`. Kullanıcı değiştirebilir.
2. **Panel:** Ekranın ortasında açılan, Spotlight benzeri pencere. Aktif uygulamanın odağını çalmaz. `Esc` ile kapanır. Dışarı tıklanınca kapanır.
3. **Arama:** Tüm öğe türlerinde bulanık (fuzzy) arama. Ad, kullanıcı adı, URI ve kart sahibi adı üzerinde çalışır. Her tuş vuruşunda sonuç güncellenir.
4. **Bağlama göre öneri:** Panel açıldığında, öne çıkan uygulamaya veya tarayıcıdaki aktif siteye uyan login öğeleri en üstte görünür.
5. **Doldurma:** Seçilen login öğesi aktif uygulamaya doldurulur. Kullanıcı adı, `Tab`, şifre. İsteğe bağlı `Enter`. TOTP kodu ayrı doldurulabilir.
6. **Kopyalama:** Kullanıcı adı, şifre, TOTP kodu ve diğer alanlar kopyalanır. Pano belirli bir süre sonra temizlenir.
7. **Öğe detayı:** Sağ tarafta seçili öğenin alanları görünür. Gizli alanlar maskeli gelir. Özel alanlar (custom fields) dahil.
8. **Büyük yazı:** Şifre büyük harflerle ekranda gösterilir.
9. **URL açma:** Öğenin web sitesi varsayılan tarayıcıda açılır.
10. **Touch ID:** İlk kilit açmadan sonra Touch ID ile kilit açılır.
11. **Klavye:** Her işlem klavye ile yapılır. Kısayollar panelin alt kısmında görünür.
12. **Öğe türleri:** Login, kart, kimlik, güvenli not, SSH anahtarı.
13. **Organizasyon kasaları:** Kişisel kasa ile birlikte organizasyon ve koleksiyon öğeleri de aranır.
14. **Menü çubuğu simgesi:** Kilit durumu, senkronizasyon, ayarlar, çıkış.
15. **Birden fazla hesap:** Kullanıcı birden fazla Bitwarden hesabı ekler (örnek: kişisel bulut hesabı ve şirketin self-hosted hesabı). Arama tüm açık hesaplarda yapılır. Her sonuç hangi hesaptan geldiğini gösterir. Her hesap ayrı kilitlenir ve ayrı açılır.

**Sürüm:** 15 özelliğin tümü ilk genel sürümde birlikte çıkar (kullanıcının kararı).

## 3. Hedef dışı (ilk sürüm)

- Windows ve Linux desteği. Çekirdek Rust'ta olduğu için sonra eklenebilir.
- Öğe oluşturma, düzenleme, silme. Uygulama kasayı yalnızca okur. (Benim kararım. Gerekçe: sunucuya hiç yazmayan bir istemci kasa verisini bozamaz.)
- Tarayıcı eklentisi.
- macOS sistem AutoFill sağlayıcısı (`ASCredentialProviderExtension`).
- Şifre üretici.
- Ek dosyaları (attachment) indirme.

## 4. Kesinlikle olmaması gerekenler (anti-goals)

- Şifreyi yanlış pencereye veya yanlış alana yazmak.
- Çözülmüş (decrypted) veriyi diske yazmak.
- Kasayı sunucuda değiştirmek veya bozmak.
- Telemetri veya üçüncü tarafa veri göndermek.
- Raycast eklentisinden yavaş olmak.
- Bitwarden adını veya logosunu ürünün kendi adı gibi kullanmak. ("for Bitwarden" ifadesi kullanılabilir.)

## 5. Kısıtlar

- **Platform:** macOS 14 (Sonoma) ve üstü. Apple Silicon ve Intel.
- **Dil:** Çekirdek Rust. Arayüz Swift (SwiftUI ve AppKit).
- **Sunucu:** bitwarden.com (US), bitwarden.eu (EU) ve self-hosted sunucular. Vaultwarden da desteklenmeli.
- **Dağıtım:** Başka kişiler kuracak. Uygulama imzalı ve notarize olmalı. Touch ID ve Keychain erişimi de imzalı uygulama ister.
- **Bitwarden onayı yok (kullanıcının kararı):** Uygulama Bitwarden'dan hiçbir onay, kayıt veya anlaşma gerektirmez. Bu yüzden uygulama yalnızca resmi açık kaynak Bitwarden istemcilerinin kullandığı API uçlarını ve istemci kimliklerini kullanır. Bitwarden alan adına bağlı hiçbir özellik (örnek: Apple Associated Domains) kullanılmaz. `bitwarden://` URL şeması kaydedilmez, çünkü bu şema resmi masaüstü uygulamasına aittir. Kanıt: `rbw` gibi resmi olmayan istemciler yıllardır onaysız çalışıyor. Risk: Bitwarden API'yi değiştirebilir veya bilinmeyen istemcileri engelleyebilir. Bu riske karşı CI'da bitwarden.com ve Vaultwarden ile düzenli entegrasyon testi çalışır.
- **Apple Developer hesabı zorunlu değil:** Tasarım hesap olmadan da çalışır (bkz. 10. bölüm). Karar ilk genel sürümden önce verilir.
- **İzinler:** Doldurma için macOS Accessibility izni gerekir. Tarayıcı URL'sini okumak için Automation izni gerekebilir.

## 6. Yaklaşımlar

| Seçenek | Açıklama | Sonuç |
|---|---|---|
| **A. Rust çekirdek ve Swift arayüz** | Kasa istemcisi, şifreleme, arama ve senkronizasyon Rust'ta. İnce SwiftUI/AppKit katmanı pencereyi gösterir. Bağlantı `uniffi` ile. | **Seçildi.** Gerçek macOS paneli, Touch ID, Accessibility, VoiceOver ve Türkçe klavye sorunsuz çalışır. Performans ve güvenlik kodu Rust'ta kalır. |
| B. Tamamen Rust (GPUI veya egui, AppKit için `objc2`) | Arayüz de Rust ile çizilir. | Elendi. Odak, metin girişi (IME) ve erişilebilirlik elle yazılır. Hata riski yüksek. |
| C. Tauri (Rust ve web arayüzü) | Rust arka uç ve HTML/CSS arayüz. | Elendi. WebView bellek kullanır, panel davranışı için eklenti gerekir, doğal görünmez. |

**Arka uç seçimi:**

| Seçenek | Sonuç |
|---|---|
| Bitwarden CLI (`bw`) | Elendi. Node.js ile çalışır, her çağrı yaklaşık 1 saniye sürer. |
| `rbw` aracını ayrı süreç olarak kullanmak | Elendi. Kullanıcı ek araç kurar. Arayüz ile iletişim metin tabanlı olur. |
| Bitwarden resmi Rust SDK (`sdk-internal`) | Elendi. Lisansı kısıtlı, crates.io'da kararlı sürüm yok. |
| **Kendi Rust istemcimiz** | **Seçildi.** Bitwarden API ve şifreleme kodu `rbw` (MIT lisansı) örnek alınarak yazılır. Kasa bellekte çözülmüş durur. Ek araç gerekmez. |

## 7. Mimari

```
+----------------------------------------------+
| QuickVault.app (Swift, LSUIElement)          |
|  - Menü çubuğu simgesi                       |
|  - Genel kısayol                             |
|  - Arama paneli (NSPanel, nonactivating)     |
|  - Touch ID (LocalAuthentication)            |
|  - Doldurma (Accessibility API, CGEvent)     |
|  - Bağlam (öne çıkan uygulama, tarayıcı URL) |
+-------------------+--------------------------+
                    | uniffi (aynı süreç)
+-------------------v--------------------------+
| quickvault-core (Rust)                       |
|  - api: giriş, 2FA, senkronizasyon           |
|  - crypto: KDF, EncString çözme, org anahtarı|
|  - vault: bellekteki çözülmüş öğeler         |
|  - search: bulanık arama indeksi             |
|  - matcher: URI eşleştirme kuralları         |
|  - totp: TOTP kodu üretimi                   |
|  - store: şifreli önbellek (disk)            |
+----------------------------------------------+
```

- Tek süreç. Uygulama arka planda sürekli çalışır. Bu sayede panel anında açılır.
- Her hesap çekirdekte ayrı bir `Account` nesnesidir: kendi sunucusu, token'ları, şifreli önbelleği, Keychain kaydı, kilit durumu ve senkronizasyon zamanlayıcısı vardır. Arama indeksi tüm açık hesapların öğelerini birlikte tutar ve her öğe hesap kimliğini taşır.
- Rust çekirdek Swift'e senkron ve asenkron fonksiyonlar sunar. Ağ işleri Rust tarafında `tokio` ile yapılır.

### 7.1 Giriş ve kilit

Kullanıcının isteği: uygulamaya özel bir kimlik sistemi olmayacak. Giriş Bitwarden'ın kendi akışları ile yapılır.

**Önemli kısıt:** Bitwarden, üçüncü taraf uygulamalara kasa erişimi veren bir "Sign in with Bitwarden" OAuth hizmeti sunmaz. Kasa istemci tarafında şifrelidir. Bu yüzden uygulama, resmi Bitwarden masaüstü uygulamasının kullandığı giriş akışlarını kendisi uygular. Kullanıcı ana şifresini Bitwarden sunucusuna değil, yerelde anahtar türetmek için uygulamaya girer. Resmi istemciler de aynı şekilde çalışır.

Desteklenen giriş yolları:

| Giriş yolu | Nasıl çalışır | İlk sürümde |
|---|---|---|
| E-posta ve ana şifre | Uygulama içi giriş ekranı | Evet |
| Kişisel API anahtarı (client_id, client_secret) ve ana şifre | Uygulama içi ekran | Evet |
| SSO ve ana şifre | Bitwarden SSO sayfası tarayıcıda açılır. Sonuç `http://localhost` yönlendirmesi ile uygulamaya döner (resmi CLI `bw login --sso` gibi, `bitwarden://` şeması kullanılmaz). Kasayı açmak için ana şifre girilir. | Evet |
| SSO ve Trusted Device Encryption (ana şifresiz) | Cihaz onayı başka bir Bitwarden cihazından veya yöneticiden istenir. | Hayır, ikinci sürüm (benim önerim, aşağıda gerekçe) |
| SSO ve Key Connector | Anahtar şirketin Key Connector sunucusundan alınır. | Hayır, ikinci sürüm |

Gerekçe: Trusted Device ve Key Connector, Bitwarden'ın en karmaşık ve en az belgelenmiş akışlarıdır. Bunlar ilk sürümü aylarca geciktirir. Kullanıcıların büyük kısmı ana şifre kullanır.

İki adımlı doğrulama:

- Authenticator (TOTP), e-posta kodu ve yeni cihaz doğrulaması (e-posta kodu): uygulama içinde. Bitwarden onayı gerekmez.
- Duo: Bitwarden'ın Duo sayfası tarayıcıda açılır. Sonuç resmi CLI'ın kullandığı yol ile alınır.
- FIDO2/WebAuthn güvenlik anahtarı: yerel `ASAuthorization` kullanılamaz, çünkü Bitwarden alan adı ile ilişki (Associated Domains) ister. Bitwarden'ın tarayıcıdaki WebAuthn sayfası `bitwarden://` şeması olmadan kullanılabiliyorsa desteklenir. Kullanılamıyorsa kullanıcı hesabındaki başka bir iki adımlı yöntemi seçer.
- Duo ve WebAuthn yolları ilk teknik denemede kontrol edilir (bkz. 7.1 sonu).

Diğer kurallar:

- KDF: PBKDF2-SHA256 ve Argon2id. Hesabın KDF ayarı sunucudan okunur.
- Organizasyon politikaları okunur ve uygulanır: en fazla kasa zaman aşımı, kasa zaman aşımı eylemi. Uygulama kullanıcının ayarını politika sınırına indirir.
- Öğe bayrakları uygulanır: "ana şifreyi tekrar sor" (master password re-prompt) işaretli öğelerde kopyalama ve doldurmadan önce ana şifre veya Touch ID istenir. "Şifreyi gizle" yetkisi olan organizasyon öğelerinde şifre gösterilmez ve kopyalanmaz, yalnızca doldurulur.
- Kilit açma: ana şifre veya Touch ID.
- Touch ID: Secure Enclave içinde `biometryCurrentSet` kurallı bir anahtar oluşturulur (CryptoKit `SecureEnclave.P256`). Kullanıcı anahtarı (user key) bu anahtar ile şifrelenir ve dosyaya yazılır. Bu yöntem Apple Developer hesabı ve Keychain yetkisi (entitlement) olmadan da çalışır. Yeni parmak izi eklenirse anahtar geçersiz olur ve ana şifre istenir.
- Touch ID süresi (1Password ile aynı, benim kararım): uygulama kapanınca veya Mac yeniden başlayınca şifreli dosya ve Secure Enclave anahtarı silinir. Bu durumda ilk kilit açma ana şifre ister. Ek olarak 14 günde bir ana şifre istenir.
- Sunucuya gönderilen istemci kimliği: resmi açık kaynak istemcilerin kimliklerinden biri (`desktop` veya `cli`), cihaz adı "QuickVault". Kayıt veya onay gerekmez. (Benim kararım. `rbw` de resmi bir istemci kimliği kullanır.)

**İlk teknik deneme (kodun geri kalanından önce):** bitwarden.com, bitwarden.eu ve Vaultwarden üzerinde şunlar denenir:

1. Ana şifre ve TOTP ile giriş, yeni cihaz doğrulaması.
2. Kişisel API anahtarı ile giriş.
3. SSO ile `localhost` yönlendirmesi.
4. Duo ile giriş.
5. WebAuthn ile giriş.

1 veya 2 çalışmazsa proje durur ve yeniden değerlendirilir. 3, 4 veya 5 çalışmazsa o yol ilk sürümden çıkarılır ve README'de belirtilir.

**Deneme sonucu (2026-12-16): DEVAM.** Ayrıntılar `docs/trials/2026-12-login-trial.md` dosyasında.

- bitwarden.com, `client_id=cli`: 1 ve 2 çalıştı. Kasa tamamen çözüldü.
- Karar: uygulama `client_id=cli` kullanır.
- Yeni kural: her istek `Bitwarden-Client-Version` header'ını gönderir. Sunucu bu header olmadan girişi reddeder. Değer, resmi CLI'ın güncel sürümüdür ve sunucunun v2 şifreleme alt sınırının üstünde kalır.
- `Bitwarden-Client-Name` header'ı gönderilmez (Duo yönlendirmesi için).
- 3, 4, 5 ve bitwarden.eu henüz denenmedi. Bu yollar uygun hesap bulununca denenir.
- Kilitleme olayları: zaman aşımı (ayarlanabilir, varsayılan 15 dakika), uyku, ekran kilidi, kullanıcı değiştirme, menüden "Kilitle".
- Kilitlenince çözülmüş veri bellekten silinir (`zeroize`).

### 7.2 Senkronizasyon ve önbellek

- Sunucudan gelen kasa verisi **şifreli haliyle** diske yazılır (`~/Library/Application Support/QuickVault/`). Bu sayede çevrimdışı çalışır ve kilit açma ağ beklemez.
- Senkronizasyon: kilit açınca, her 5 dakikada bir ve menüden elle. Önce ucuz `revision-date` isteği yapılır. Tarih değiştiyse tam senkronizasyon yapılır.
- Organizasyon anahtarları çözülür. Organizasyon öğeleri kişisel öğeler ile birlikte gösterilir.

### 7.3 Arama ve öneri

- Arama indeksi kilit açınca bellekte kurulur.
- Sıralama: eşleşme puanı, sonra son kullanım ve kullanım sıklığı. Kullanım bilgisi yerel ve şifreli tutulur.
- Bağlam: panel açılmadan önce öne çıkan uygulamanın bundle ID değeri alınır. Tarayıcı ise aktif sekmenin URL'si okunur (Safari, Chrome, Edge, Brave, Arc). Firefox URL'si Accessibility ile okunmaya çalışılır, okunamazsa öneri uygulama adına göre yapılır.
- URI eşleştirme Bitwarden kurallarına uyar: base domain, host, starts with, exact, regex, never.

### 7.4 Doldurma

- Panel açılmadan önce hedef uygulama ve odaktaki alan kaydedilir.
- Kullanıcı öğeyi seçince panel kapanır, hedef uygulama tekrar öne gelir.
- **Güvenlik kontrolü 1:** Doldurmadan önce öne çıkan uygulama kaydedilen uygulama ile aynı olmalı. Aynı değilse doldurma yapılmaz ve kullanıcı uyarılır.
- **Güvenlik kontrolü 2 (tarayıcı):** Öğenin URI değeri aktif sekmenin URL'si ile Bitwarden kurallarına göre eşleşmeli. Eşleşmezse veya URL okunamazsa uygulama kullanıcıdan onay ister. Onay ekranı sitenin alan adını gösterir. (Benim kararım. Gerekçe: oltalama sekmesine şifre yazmayı önler.)
- Yöntem: önce Accessibility API ile alan değeri yazılır. Bu çalışmazsa `CGEvent` ile tuş vuruşu gönderilir.
- Odaktaki alan şifre alanı ise yalnızca şifre doldurulur.

### 7.5 Kopyalama

- Pano içeriği `org.nspasteboard.ConcealedType` ile işaretlenir. Pano yöneticileri bu içeriği kaydetmez.
- Pano 90 saniye sonra temizlenir (ayarlanabilir). İçerik değiştiyse temizlenmez.

## 8. Performans hedefleri

| Ölçüm | Hedef |
|---|---|
| Kısayoldan panelin görünmesine kadar | 50 ms altı |
| Tuş vuruşundan sonuç güncellenmesine kadar (10.000 öğe) | 5 ms altı |
| Touch ID ile kilit açma (sistem ekranı hariç) | 100 ms altı |
| Ana şifre ile kilit açma | KDF ayarına bağlı, 1 saniye altı (varsayılan Argon2id) |
| Boşta bellek kullanımı | 80 MB altı |
| Boşta CPU kullanımı | yaklaşık %0 |

## 9. Güvenilirlik

- Uygulama sunucuya yazmaz. Kasa bozulma riski yok.
- Şifreleme kodu Bitwarden'ın test verileri ile test edilir.
- API istemcisi kayıtlı sunucu yanıtları ile test edilir. Vaultwarden ile entegrasyon testi yapılır.
- Doldurma güvenlik kontrolü için birim testleri yazılır.
- Hata durumunda uygulama kasayı kilitler. Açık kasa ile hatalı durumda kalmaz.

## 10. Dağıtım ve lisans

Kullanıcının kararı: herkese açık, açık kaynak.

- Kod GitHub'da açık kaynak. Lisans: GPL-3.0 (benim kararım. Gerekçe: Bitwarden istemcileri de GPL-3.0. `rbw` kodu MIT lisanslı ve GPL ile uyumlu.)
- İmzalı ve notarize `.dmg`, GitHub Releases üzerinden.
- Homebrew cask (ana `homebrew-cask` deposu).
- Otomatik güncelleme: Sparkle. Güncelleme beslemesi (appcast) GitHub Pages üzerinde. Güncellemeler EdDSA ile imzalı.
- Derleme ve imzalama GitHub Actions ile yapılır.
- **Apple Developer ID hesabı (yıllık 99 USD) zorunlu değil.** Karar ilk genel sürümden önce verilir. Kod iki durumda da aynıdır, yalnızca imzalama adımı değişir.
  - Hesap ile: Developer ID imzası ve notarize. Ana `homebrew-cask` deposu.
  - Hesap olmadan: her sürüm aynı kendi imzalı (self-signed) sertifika ile imzalanır. Bu sayede Accessibility izni güncellemelerde korunur. Kullanıcı ilk açılışta Sistem Ayarları'ndan "Yine de Aç" düğmesine basar. Homebrew için projenin kendi tap deposu kullanılır.
- Ürün adında "Bitwarden" kelimesi ve Bitwarden logosu kullanılmaz. README "for Bitwarden" ifadesini kullanır ve Bitwarden ile resmi bağı olmadığını belirtir.
- Uygulama çok kullanıcılı bir genel üründür. Bu yüzden belgeler, hata bildirimi şablonu ve güvenlik açığı bildirme süreci (`SECURITY.md`) gerekir.

## 11. Kullanıcının kararları

- Yapı: A (Rust çekirdek ve Swift arayüz).
- Kapsam: 1Password Quick Access'in yapabildiği her şey.
- Öncelikler: hız, en iyi kullanıcı deneyimi, güvenilirlik.
- Kullanıcılar: Raycast kullanmayan herkes. Genel, açık kaynak ürün.
- Giriş: Bitwarden'ın kendi giriş akışları. Uygulamaya özel kimlik sistemi yok.
- Birden fazla hesap desteklenir.
- 15 özellik ilk genel sürümde birlikte çıkar.
- Uygulama Bitwarden'dan hiçbir onay gerektirmez.

## 12. Benim kararlarım (düzeltilebilir)

- Çalışma adı QuickVault.
- Trusted Device Encryption ve Key Connector girişleri ikinci sürümde.
- Tarayıcıda doldurmadan önce URI ve sekme URL'si eşleşmeli, eşleşmezse onay istenir.
- Touch ID Secure Enclave ve şifreli dosya ile çalışır. Kayıt uygulama kapanınca ve Mac yeniden başlayınca silinir.
- Sunucuya resmi bir istemci kimliği ile bağlanılır. Giriş yolları ilk iş olarak denenir.
- SSO `localhost` yönlendirmesi kullanır. `bitwarden://` şeması kaydedilmez.
- Apple Developer hesabı kararı ilk genel sürüme kadar bekler.
- Lisans GPL-3.0.
- İlk sürüm yalnızca macOS 14 ve üstü.
- Uygulama kasayı yalnızca okur.
- Arka uç olarak kendi Rust istemcimiz.
- Varsayılan kilit zaman aşımı 15 dakika, pano temizleme 90 saniye.

## 13. Geliştiriciye bırakılanlar

- Bulanık arama algoritması ve kütüphanesi (örnek: `nucleo`).
- `uniffi` arayüzünün ayrıntıları.
- Panel görsel tasarımı (macOS sistem görünümüne uygun olmalı).
- Ayarlar ekranının düzeni.
- Proje klasör yapısı ve derleme araçları.
