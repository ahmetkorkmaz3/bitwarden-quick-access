# 1Password kısayolları ve kullanım alışkanlıkları: QuickVault için analiz

Tarih: 2026-12-17

## Kaynaklar

Okunan sayfalar (hepsi HTTP 200):

1. https://support.1password.com/keyboard-shortcuts/ (yayın: 3 Eylül 2026)
2. https://support.1password.com/quick-access/
3. https://support.1password.com/mac-universal-autofill/
4. https://support.1password.com/getting-started-browser/
5. https://support.1password.com/search-1password/
6. https://support.1password.com/unlock-auto-lock/
7. https://support.1password.com/touch-id-mac/

Not: Sayfa, tuşları bitişik yazar ("OptionCommandBackslash"). Tablolardaki ayrım bize aittir.

## 1. Kısayol envanteri (Mac)

### 1.1 Genel (global) kısayollar

Ayar yeri: Settings > General. Uygulama açık ve kilitsiz olmalı.

| Tuş | İşlem |
|---|---|
| (varsayılan yok) | 1Password'ü göster |
| ⌥⌘\ | Quick Access'i aç (macOS 26 ve öncesi: ⇧⌘Space) |
| ⇧⌘L | 1Password'ü kilitle |
| ⌘\ | Autofill (Universal Autofill) |

### 1.2 Quick Access

| Tuş | İşlem |
|---|---|
| ⌥⌘\ | Quick Access'i aç veya kapat |
| Esc | Arama alanını temizle |
| ⌘1 | Tüm hesaplar |
| ⌘2 … ⌘9 | Hesap veya koleksiyon değiştir |
| → | Tüm eylemleri göster |
| ⌘C | Kullanıcı adını veya birincil alanı kopyala |
| ⇧⌘C | Parolayı kopyala |
| ⌥⌘C | Tek kullanımlık kodu (TOTP) kopyala |
| ⌘O | Öğe ayrıntısını yeni pencerede aç |
| ⌥↩ | Siteyi aç ve doldur |
| ⇧↩ | Öndeki uygulamaya doldur |
| ⇧⌘O | Öğeyi ana uygulamada aç |

Belgede yazmayan davranışlar: düz ↩, ↑/↓ ve Tab. Düz ↩ için bir eylem tanımlı değil.

### 1.3 Ana uygulama

| Tuş | İşlem |
|---|---|
| ⌘/ | Kısayol listesini göster |
| ⌘, | Ayarlar |
| ⌘F / ⌥⌘F | Ara / Bu listede bul |
| Esc | Aramayı temizle veya düzenlemeyi iptal et |
| ⌘1, ⌘2 … ⌘9 | Hesap ve koleksiyon değiştir |
| ⌘[ / ⌘] | Geri / ileri |
| ↑ ↓ ← → | Satır ve bölüm arasında odak |
| ↩ veya Space | Odaktaki öğeyi çalıştır |
| ⌘C / ⇧⌘C / ⌥⌘C | Kullanıcı adı / parola / TOTP kopyala |
| ⇧⌘F | Siteyi tarayıcıda aç ve doldur |
| ⌘O | Öğeyi yeni pencerede aç |
| ⌘N / ⌘E / ⌘S | Yeni öğe / düzenle / kaydet |
| ⌘R | Gizli alanları göster veya gizle |
| ⌥ (basılı tut) | Gizli alanları geçici göster (ayar gerekir) |
| Delete / ⌘Delete | Arşivle / sil |
| ⇧⌘D | Kenar çubuğunu aç veya kapat |
| ⌘+ / ⌘- / ⌘0 | Yakınlaştır / uzaklaştır / gerçek boyut |
| ⌘M / ⌘W | Küçült / pencereyi kapat |

### 1.4 Tarayıcı açılır penceresi (eklenti)

| Tuş | İşlem |
|---|---|
| ⇧⌘X | Aç veya kapat (Chrome, Edge, Brave, Safari) |
| ⌘. | Aç veya kapat (Firefox) |
| ⌘F | Ara |
| ⌘D | Kasa listesi |
| ⌘↓ | Kategori menüsü |
| ↑ ↓ ← → | Kategori, öğe, alan ve ayrıntı arasında gez |
| ↩ | Seçili alanı kopyala veya varsayılan eylemi yap |
| ⌘C / ⇧⌘C / ⌃⇧⌘C | Kullanıcı adı / parola / TOTP kopyala |
| ⌘↩ | Yeni sekmede aç ve doldur |
| ⌘O / ⌘I / ⌘E | Ayrı pencere / yeni öğe / düzenle |
| ⌃⌥ | Gizli alanları geçici göster |
| ⌘G | Parola üreteci |
| ⇧⌘L | Kilitle |
| Esc | Kapat |

Giriş istemi (inline menü): ↩ veya Space giriş yapar. ↓ diğer giriş yöntemlerini gösterir. Esc kapatır.

### 1.5 Diğer platformlar (özet)

- Windows ve Linux (X11): ⌘ yerine Ctrl. Quick Access: Ctrl+Shift+Space. Kilit: Ctrl+Shift+L. Doldurma: Ctrl+\.
- Windows ve Linux'ta ⇧↩ (öndeki uygulamaya doldur) yok. Bu eylem yalnızca Mac'te var.
- Linux Wayland: uygulama içi global kısayol yok. Kullanıcı `1password --quick-access` komutunu masaüstü ortamına bağlar.
- iOS (harici klavye): ⌘ basılı tutunca kısayol listesi çıkar. ⌘D favoriye ekler.

## 2. Kullanım özellikleri

| Özellik | Davranış | Varsayılan |
|---|---|---|
| Quick Access önerileri | Açık uygulamalara ve sık kullanılan öğelere göre öneri | Açık |
| Hesap kapsamı | Arama alanındaki simge ile hesap veya "All Accounts" seçimi | Tüm hesaplar |
| Universal Autofill (⌘\) | Uygulama, site, yönetici istemi ve Terminal `sudo` için doldurur | — |
| Tek eşleşme | Doğrudan doldurur | — |
| Çok eşleşme | Seçim için Quick Access açılır | — |
| Uygulama bağı | "Allow Once", "Always Allow" veya "Cancel". "Always Allow" öğeyi uygulamaya bağlar | — |
| Otomatik gönder | "Submit automatically with Universal Autofill" | Belgeye göre açık |
| Pano temizleme | Kopyalanan parola ve kodu 90 saniye sonra siler | Açık |
| Arama | Başlık, bölüm, alan ve not içinde arar. Tırnak ile tam ifade | — |
| Filtre sözdizimi | `=favorite`, `=tag:`, `=vault:`, `=category:`, `=untagged`, `=passkey` | — |
| Kilit | Cihaz kilitlenince veya uyuyunca. Boşta kalma süresi ayarı | Belgede yok |
| Touch ID | Belirli aralıkla hesap parolası tekrar istenir | Belgede yok |
| Büyük yazı | Tarayıcı eklentisinde alan yanındaki menüden | — |
| Sürükle bırak | Giriş öğesini başka uygulamaya sürükleme | — |

## 3. Deneyim analizi

### 3.1 Kısayol tasarımının kuralları

1. **Modifier = alan.** ⌘C, ⇧⌘C ve ⌥⌘C üç platformda ve üç yüzeyde (uygulama, Quick Access, eklenti) aynı sırayı izler: kullanıcı adı, parola, kod. Tek istisna eklentide TOTP için ⌃⇧⌘C (⌥⌘C tarayıcıda çakışıyor).
2. **Modifier + ↩ = doldurma türü.** ⇧↩ öndeki uygulama, ⌥↩ siteyi aç ve doldur. Eklentide ⌘↩ yeni sekme.
3. **⌘1…⌘9 = kapsam.** Hesap ve koleksiyon değişimi her yüzeyde aynı.
4. **Keşif için tek giriş.** ⌘/ listeyi açar. Quick Access'te → eylem menüsünü açar.
5. **Global kısayol sayısı az.** Yalnızca dört global kısayol var. Kalan her şey yüzey içinde.

### 3.2 Kullanıcı alışkanlıkları (çıkarım)

Bu bölüm belgeye dayalı bir çıkarımdır. Kullanıcı verisi değildir.

1. **Kas hafızası kopyalamada.** ⌘C ile kullanıcı adı, ⇧⌘C ile parola uzun süreli 1Password kullanıcısında yerleşik bir alışkanlıktır.
2. **Doldurma iki yoldan.** Uygulamada ⌘\ (arama yok, bağlam ile), Quick Access'te seçim. Çok eşleşmede ⌘\ Quick Access'e düşer. Kullanıcı tek kısayolu öğrenir, gerisini sistem çözer.
3. **Arama yerine öneri.** Quick Access önerileri açık uygulamaya göre sıralar. Kullanıcı çoğu zaman yazmadan seçer.
4. **Kısayol değişimi bir kırılma noktası.** macOS 27 ile Quick Access ⇧⌘Space'ten ⌥⌘\'e geçti. ⇧⌘Space alışkanlığı olan kullanıcılar boşta kaldı.
5. **Klavye ve fare birlikte.** Quick Access belgesi işlemleri fare ile anlatır ("select the ellipsis"). Klavye yolu ayrı bir tabloda. Klavye öncelikli kullanıcı tabloyu bulmak zorunda.

## 4. QuickVault ile karşılaştırma

| İşlem | 1Password Quick Access | QuickVault | Durum |
|---|---|---|---|
| Paneli aç | ⌥⌘\ (eski: ⇧⌘Space) | ⇧⌘Space | Eski 1Password ile aynı |
| Kullanıcı adı kopyala | ⌘C | ⌘C | Aynı (2026-12-17 değişikliği) |
| Parola kopyala | ⇧⌘C | ⇧⌘C | Aynı (2026-12-17 değişikliği) |
| TOTP kopyala | ⌥⌘C | ⌥⌘C | Aynı |
| Öndeki uygulamaya doldur | ⇧↩ | ↩ | Farklı, QuickVault daha kısa |
| Siteyi aç ve doldur | ⌥↩ | yok (⌘O yalnızca açar) | Eksik |
| TOTP doldur | yok | ⌥↩ | **Çakışma:** aynı tuş, farklı iş |
| Doldur ve gönder | Ayar ile (otomatik gönder) | ⌘↩ | QuickVault daha açık |
| ⌘O | Ayrıntıyı yeni pencerede aç | Siteyi aç | **Çakışma** |
| Eylem menüsü | → | ⌘K | Farklı |
| Göster / gizle | ⌘R | ⌘R | Aynı |
| Büyük yazı | Quick Access'te yok | ⌘L | QuickVault'ta fazladan |
| Kısayol listesi | ⌘/ (ana uygulama) | ⌘/ | Aynı |
| Hesap değiştir | ⌘1…⌘9 | yok | Eksik |
| Global kilit | ⇧⌘L | yok | Eksik |
| Global doldur (aramasız) | ⌘\ | yok | Eksik |
| Pano temizleme | 90 sn | 90 sn | Aynı |

## 5. Öneriler

Öncelik sırasıyla:

1. **⌘C / ⇧⌘C sırası: yapıldı (2026-12-17).** ⌘C kullanıcı adını kopyalar. Kullanıcı adı yoksa ana alanı kopyalar. ⇧⌘C parolayı veya ana alanı kopyalar.
2. **⌥↩ ve ⌘O çakışmasını belgelendir veya çöz.** 1Password'de ⌥↩ siteyi açıp doldurur. QuickVault'ta kod doldurur. Yanlış tuş yanlış alana kod yazabilir.
3. **⌘1…⌘9 ile hesap kapsamı ekle.** QuickVault çoklu hesabı destekliyor. Kapsam değişimi bu özelliği klavyeden erişilir yapar.
4. **"Siteyi aç ve doldur" eylemi ekle.** ⌘O zaten siteyi açıyor. Doldurma adımı eksik.
5. **Global aramasız doldurma (⌘\ benzeri) düşün.** Tek eşleşmede doğrudan doldur, çok eşleşmede paneli aç. Bu, 1Password'ün en kısa yoludur.

Ek fikirler (öncelik düşük): global kilit kısayolu, → ile eylem menüsü (⌘K'ye ek), `=favorite` gibi arama filtreleri, ⌥ basılı tutunca gizli alanları geçici gösterme.

## 6. Belgede olmayan bilgiler

- Quick Access'te ↑/↓, Tab ve düz ↩ davranışı.
- Kilit ve Touch ID varsayılan süreleri.
- Quick Access içinde büyük yazı ve TOTP gösterimi.
- Son kullanılan öğeler listesi.

Bu boşluklar için 1Password'ü elle denemek gerekir.
