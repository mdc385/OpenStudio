// Shared prompt-suggestion engine for OpenStudio (desktop + Android). Pure std Rust, no dependencies.
//
// Input: every prompt the user has sent to the model (PromptSample { text, ts }), newest last.
// Output: up to 3 personalized prompt ideas that lean strongly toward what the user already
// loves (favorite categories, styles, lighting, moods, recurring personal subjects) while
// mixing in fresh twists so the suggestions keep evolving as the history grows.
//
// Included by:
//   D:\ZImage\App\studio\src\main.rs              (include!("../../../shared/prompt_algo.rs"))
//   D:\ZImage\Mobile\OpenStudioMobile\src\lib.rs  (include!("../../../shared/prompt_algo.rs"))

#[derive(Clone, Debug, Default)]
pub struct PromptSample {
    pub text: String,
    pub ts: u64,
}

type ModDef = (
    &'static [&'static str], // English detection keys
    &'static [&'static str], // Arabic detection keys
    &'static str,            // English output phrase
    &'static str,            // Arabic output phrase
);

fn has_arabic(s: &str) -> bool {
    s.chars().any(|c| matches!(c as u32, 0x0600..=0x06FF | 0x0750..=0x077F | 0x08A0..=0x08FF | 0xFB50..=0xFDFF | 0xFE70..=0xFEFF))
}

fn tokens_lower(s: &str) -> Vec<String> {
    let mut out = Vec::new();
    let mut cur = String::new();
    for ch in s.chars() {
        if ch.is_alphanumeric() {
            if ch.is_ascii() {
                cur.push(ch.to_ascii_lowercase());
            } else {
                cur.push(ch);
            }
        } else if !cur.is_empty() {
            out.push(std::mem::take(&mut cur));
        }
    }
    if !cur.is_empty() {
        out.push(cur);
    }
    out
}

fn norm_en(s: &str) -> String {
    tokens_lower(s).into_iter().filter(|t| t.is_ascii()).collect::<Vec<_>>().join(" ")
}

fn sample_weight(rank_from_newest: usize) -> f32 {
    // newest prompt = 1.0, each older one decays a little (still keeps long-term taste)
    0.93_f32.powi(rank_from_newest.min(120) as i32)
}

// ------------------------------------------------------------------ lexicons
const STYLES: &[ModDef] = &[
    (&["cinematic", "film still", "movie still", "filmic"], &["سينمائي", "لقطة فيلم"], "cinematic", "سينمائي"),
    (&["photorealistic", "realistic", "hyperrealistic", "photograph", "dslr", "raw photo"], &["واقعي", "فوتوغرافي", "حقيقية"], "photorealistic", "واقعي مفرط"),
    (&["anime", "manga", "anime style"], &["أنمي", "مانغا"], "anime illustration", "رسم أنمي"),
    (&["watercolor", "water colour"], &["ألوان مائية", "مائية"], "watercolor painting", "ألوان مائية"),
    (&["oil painting", "impasto"], &["زيتية", "لوحة زيت"], "oil painting", "لوحة زيتية"),
    (&["ink wash", "ink", "sumi-e", "brush ink"], &["حبر", "بالحبر"], "ink wash painting", "رسم بالحبر"),
    (&["digital painting", "digital art", "concept art", "illustration", "drawing"], &["رسم رقمي", "فن رقمي", "رسم توضيحي"], "digital painting", "رسم رقمي"),
    (&["3d render", "3d", "octane", "unreal engine", "cgi"], &["ثلاثي الأبعاد", "رندر"], "3d render", "ثلاثي الأبعاد"),
    (&["pixel art", "8-bit", "16-bit", "pixel"], &["بكسل"], "pixel art", "فن البكسل"),
    (&["dark fantasy", "gothic", "grimdark"], &["خيال مظلم", "قوطي"], "dark fantasy art", "فن خيال مظلم"),
    (&["ghibli", "studio ghibli"], &["جيبلي"], "studio ghibli style", "بأسلوب استوديو جيبلي"),
    (&["minimalist", "minimal", "flat design", "vector", "line art"], &["بسيط", "فيكتور", "خطوط"], "minimalist vector art", "فن بسيط"),
    (&["vintage", "retro", "poster", "80s", "90s", "synthwave"], &["قديم", "ريترو", "ملصق", "ثمانينات"], "vintage retro poster", "ملصق قديم"),
    (&["surreal", "surrealist", "dreamlike", "dreamscape"], &["سريالي", "حالم"], "surrealist dreamscape", "سريالي حالم"),
    (&["cartoon", "comic", "comic book"], &["كرتون", "كوميك"], "cartoon style", "كرتون"),
];

const LIGHTS: &[ModDef] = &[
    (&["golden hour", "sunrise", "sunset", "warm light"], &["الساعة الذهبية", "غروب", "شروق"], "golden hour light", "ضوء الساعة الذهبية"),
    (&["morning light", "soft light", "daylight", "natural light", "soft lighting"], &["ضوء الصباح", "إضاءة ناعمة", "ضوء ناعم"], "soft morning light", "ضوء الصباح الناعم"),
    (&["neon", "neon lights", "neon lighting"], &["نيون"], "neon lighting", "أضواء نيون"),
    (&["moonlight", "moonlit", "full moon", "night"], &["ضوء القمر", "القمر"], "moonlight", "ضوء القمر"),
    (&["candlelight", "candle", "fireplace", "firelight"], &["ضوء الشموع", "الشموع"], "candlelight", "ضوء الشموع"),
    (&["rim light", "backlight", "backlit", "contre-jour"], &["إضاءة خلفية", "خلفية درامية"], "dramatic rim light", "إضاءة خلفية درامية"),
    (&["god rays", "volumetric", "volumetric light", "sunbeams", "rays"], &["أشعة", "حجمية"], "volumetric god rays", "أشعة ضوء حجمية"),
    (&["twilight", "dusk", "blue hour", "evening glow"], &["الغسق", "الغروب"], "twilight glow", "وهج الغسق"),
    (&["studio lighting", "studio light", "softbox"], &["إضاءة استوديو"], "studio lighting", "إضاءة استوديو"),
    (&["hazy light", "fog light", "misty light"], &["ضوء ضبابي"], "misty backlight", "ضوء خلفي ضبابي"),
    (&["warm glow", "orange sky", "sunset glow"], &["وهج الغروب", "وهج دافئ"], "warm sunset glow", "وهج الغروب الدافئ"),
    (&["window light", "sunlit", "sunlight through window"], &["ضوء النافذة", "نافذة"], "soft window light", "ضوء النافذة الناعم"),
];

const MOODS: &[ModDef] = &[
    (&["serene", "peaceful", "calm", "tranquil", "quiet"], &["هادئ", "هادئة", "سلمي", "سلمية"], "serene", "هادئة"),
    (&["dramatic", "intense", "moody"], &["درامي", "درامية", "قوية"], "dramatic", "درامية"),
    (&["mysterious", "mystery", "eerie", "haunting"], &["غامض", "غامضة"], "mysterious", "غامضة"),
    (&["epic", "grand", "heroic"], &["ملحمي", "ملحمية"], "epic", "ملحمية"),
    (&["cozy", "warm", "inviting"], &["دافئ", "دافئة"], "cozy", "دافئة"),
    (&["dreamy", "ethereal", "whimsical"], &["حالم", "حالمة", "أثيري"], "dreamy", "حالمة"),
    (&["melancholic", "sad", "lonely", "somber"], &["حزين", "حزينة"], "melancholic", "حزينة"),
    (&["vibrant", "colorful", "lively"], &["نابض", "نابضة", "ملون"], "vibrant", "نابضة بالحياة"),
    (&["magical", "enchanting", "spellbinding"], &["ساحر", "ساحرة"], "magical", "ساحرة"),
    (&["romantic", "tender", "lovely"], &["رومانسي", "رومانسية"], "romantic", "رومانسية"),
    (&["nostalgic", "nostalgia"], &["حنيني", "حنينية"], "nostalgic", "حنينية"),
];

const QUALITIES: &[ModDef] = &[
    (&["ultra detailed", "extremely detailed", "hyper detailed"], &["تفاصيل فائقة", "فائقة الدقة"], "ultra detailed", "تفاصيل فائقة الدقة"),
    (&["masterpiece", "award winning", "award-winning"], &["تحفة فنية", "احترافي"], "masterpiece", "تحفة فنية"),
    (&["best quality", "high quality", "top quality"], &["أفضل جودة", "جودة عالية"], "best quality", "أفضل جودة"),
    (&["sharp focus", "crisp focus", "sharp details"], &["تركيز حاد"], "sharp focus", "تركيز حاد"),
    (&["intricate details", "intricate", "fine details"], &["تفاصيل دقيقة"], "intricate details", "تفاصيل دقيقة"),
    (&["8k", "uhd"], &["8k"], "8k", "دقة 8k"),
    (&["4k"], &["4k"], "4k", "دقة 4k"),
    (&["highly detailed", "detailed"], &["عالي التفاصيل"], "highly detailed", "عالي التفاصيل"),
];

const GENERIC_TWISTS: &[(&str, &str)] = &[
    ("intricate background details", "تفاصيل خلفية دقيقة"),
    ("dramatic composition", "تكوين درامي"),
    ("depth of field", "عمق ميداني"),
    ("soft bokeh", "بوكيه ناعم"),
    ("vibrant color palette", "لوحة ألوان نابضة"),
    ("muted cinematic palette", "ألوان سينمائية هادئة"),
    ("volumetric fog", "ضباب حجمي"),
    ("reflections on water", "انعكاسات على الماء"),
    ("floating particles of light", "جزيئات ضوء متطايرة"),
    ("wide-angle shot", "لقطة واسعة"),
    ("close-up shot", "لقطة قريبة"),
    ("a sense of quiet wonder", "إحساس بالدهشة الهادئة"),
];

struct CatDef {
    keys_en: &'static [&'static str],
    keys_ar: &'static [&'static str],
    subj_en: &'static [&'static str],
    subj_ar: &'static [&'static str],
    twist_en: &'static [&'static str],
    twist_ar: &'static [&'static str],
    def_style: (&'static str, &'static str),
    def_light: (&'static str, &'static str),
}

const CATS: &[CatDef] = &[
    // 0 — anime
    CatDef {
        keys_en: &["anime", "manga", "waifu", "chibi", "shonen", "shojo", "kawaii", "sakura", "senpai"],
        keys_ar: &["أنمي", "مانغا", "كاواي", "شونين", "ساكورا"],
        subj_en: &["anime girl with flowing hair", "young anime swordsman in a bamboo forest", "anime heroine in a neon-lit city", "chibi anime adventurer", "anime student under cherry blossoms", "anime fox spirit with nine tails"],
        subj_ar: &["فتاة أنمي بشعر متطاير", "سياف أنمي شاب في غابة خيزران", "بطلة أنمي في مدينة مضاءة بالنيون", "مغامر أنمي صغير", "طالبة أنمي تحت أزهار الكرز", "روح ثعلب أنمي بتسعة أذيال"],
        twist_en: &["dynamic pose", "sparkling eyes", "detailed hair strands", "expressive face", "flowing fabric", "dramatic angle"],
        twist_ar: &["وضعية ديناميكية", "عيون متلألئة", "خصلات شعر مفصلة", "وجه معبّر", "قماش متطاير", "زاوية درامية"],
        def_style: ("anime illustration", "رسم أنمي"),
        def_light: ("soft morning light", "ضوء الصباح الناعم"),
    },
    // 1 — portrait
    CatDef {
        keys_en: &["portrait", "face", "closeup", "close-up", "selfie", "woman", "man", "girl", "boy", "warrior", "princess", "knight", "samurai", "soldier", "character", "eyes", "lady", "gentleman", "queen", "king", "witch"],
        keys_ar: &["بورتريه", "وجه", "فتاة", "امرأة", "رجل", "محارب", "أميرة", "فارس", "ساموراي", "شخصية", "عيون", "ملكة", "سيدة"],
        subj_en: &["close-up portrait of a young woman", "portrait of a wise old warrior", "regal portrait of an Arabian princess", "portrait of a mysterious knight", "candid portrait of a smiling child", "portrait of a wandering samurai"],
        subj_ar: &["بورتريه قريب لامرأة شابة", "بورتريه لمحارب عجوز حكيم", "بورتريه ملكي لأميرة عربية", "بورتريه لفارس غامض", "بورتريه عفوي لطفل مبتسم", "بورتريه ساموراي متجول"],
        twist_en: &["intense gaze", "wind-blown hair", "detailed eyes", "traditional embroidered clothing", "dramatic shadows on the face", "gentle expression"],
        twist_ar: &["نظرة حادة", "شعر تلاعبه الريح", "عيون مفصلة", "ملابس تقليدية مطرزة", "ظلال درامية على الوجه", "تعبير لطيف"],
        def_style: ("cinematic portrait photography", "تصوير بورتريه سينمائي"),
        def_light: ("dramatic rim light", "إضاءة خلفية درامية"),
    },
    // 2 — nature
    CatDef {
        keys_en: &["landscape", "mountain", "mountains", "lake", "river", "waterfall", "forest", "woods", "beach", "ocean", "sea", "sunset", "sunrise", "valley", "meadow", "garden", "flowers", "cherry blossom", "cherry blossoms", "snow", "desert", "canyon", "island", "hills", "trees", "nature", "clouds", "autumn", "spring"],
        keys_ar: &["جبل", "جبال", "بحيرة", "غابة", "نهر", "شلال", "شاطئ", "بحر", "غروب", "شروق", "وادي", "حديقة", "زهور", "أزهار", "الكرز", "ثلج", "صحراء", "جزيرة", "تلال", "أشجار", "طبيعة", "سماء", "سحاب", "خريف", "ربيع"],
        subj_en: &["a misty mountain lake at dawn", "a hidden waterfall in an ancient forest", "a quiet beach under a pastel sunset", "a snow-covered pine forest under the northern lights", "a winding river through autumn hills", "a field of wildflowers under a dramatic sky"],
        subj_ar: &["بحيرة جبلية ضبابية عند الفجر", "شلال مخفي في غابة قديمة", "شاطئ هادئ تحت غروب وردي", "غابة صنوبر مغطاة بالثلوج تحت الشفق القطبي", "نهر متعرج بين تلال الخريف", "حقل زهور برية تحت سماء درامية"],
        twist_en: &["reflections on calm water", "soft mist drifting between trees", "distant birds in the sky", "lush foreground details", "a lone tree on the horizon", "sunbeams breaking through clouds"],
        twist_ar: &["انعكاسات على مياه هادئة", "ضباب ناعم بين الأشجار", "طيور بعيدة في السماء", "تفاصيل غنية في المقدمة", "شجرة وحيدة في الأفق", "أشعة شمس تخترق السحاب"],
        def_style: ("cinematic landscape photography", "تصوير طبيعة سينمائي"),
        def_light: ("golden hour light", "ضوء الساعة الذهبية"),
    },
    // 3 — animal
    CatDef {
        keys_en: &["fox", "cat", "kitten", "dog", "puppy", "wolf", "lion", "tiger", "bird", "eagle", "owl", "horse", "deer", "panda", "rabbit", "bunny", "bear", "whale", "dolphin", "butterfly", "penguin", "elephant", "giraffe", "animal", "wildlife"],
        keys_ar: &["ثعلب", "قطة", "كلب", "ذئب", "أسد", "نمر", "طائر", "نسر", "بومة", "حصان", "غزال", "باندا", "أرنب", "دب", "حوت", "دلفين", "فراشة", "بطريق", "فيل", "زرافة", "حيوان"],
        subj_en: &["a red fox in a snowy forest", "a majestic lion resting on a rock", "a curious kitten in warm sunlight", "a wise owl on a moonlit branch", "a wolf howling at a full moon", "a deer standing in a misty meadow"],
        subj_ar: &["ثعلب أحمر في غابة ثلجية", "أسد مهيب يستريح على صخرة", "قطة صغيرة فضولية تحت شمس دافئة", "بومة حكيمة على غصن تحت ضوء القمر", "ذئب يعوي في وجه البدر", "غزال يقف في مرج ضبابي"],
        twist_en: &["detailed fur texture", "catching the light in its eyes", "playful pose", "soft bokeh background", "wildlife photography style", "a dusting of snow on its fur"],
        twist_ar: &["ملمس فرو مفصّل", "الضوء يلمع في عينيه", "وضعية مرحة", "خلفية بوكيه ناعمة", "أسلوب تصوير حياة برية", "لمسة ثلج على فروه"],
        def_style: ("wildlife photography", "تصوير حياة برية"),
        def_light: ("golden hour light", "ضوء الساعة الذهبية"),
    },
    // 4 — fantasy
    CatDef {
        keys_en: &["dragon", "castle", "wizard", "magic", "magical", "fairy", "elf", "kingdom", "phoenix", "unicorn", "spell", "enchanted", "ruins", "temple", "sorceress", "myth", "mythical", "fantasy", "potion", "alchemist"],
        keys_ar: &["تنين", "قلعة", "ساحر", "سحر", "خيال", "جنية", "مملكة", "أسطورة", "عنقاء", "يونيكورن", "تعويذة", "مسحور", "أطلال", "معبد", "ساحرة", "خيالية", "أسطوري"],
        subj_en: &["an ancient dragon perched on a cliff", "a floating castle among the clouds", "a magical forest with glowing mushrooms", "a wizard's tower under a starry sky", "an enchanted waterfall with glowing crystals", "a phoenix rising from golden flames"],
        subj_ar: &["تنين قديم فوق جرف صخري", "قلعة عائمة بين السحاب", "غابة سحرية بفطر متوهج", "برج ساحر تحت سماء مرصعة بالنجوم", "شلال مسحور ببلورات متوهجة", "طائر عنقاء ينهض من لهب ذهبي"],
        twist_en: &["glowing runes", "swirling magical particles", "epic scale", "intricate armor details", "wisps of luminous mist", "ancient carved stones"],
        twist_ar: &["رموز متوهجة", "جزيئات سحرية دوارة", "مقياس ملحمي", "تفاصيل دروع دقيقة", "خيوط ضباب مضيء", "حجارة قديمة منقوشة"],
        def_style: ("dark fantasy digital painting", "رسم رقمي خيال مظلم"),
        def_light: ("moonlight", "ضوء القمر"),
    },
    // 5 — sci-fi
    CatDef {
        keys_en: &["cyberpunk", "robot", "mech", "android", "spaceship", "space", "galaxy", "nebula", "alien", "futuristic", "neon", "hologram", "cyber", "sci-fi", "sci fi", "astronaut", "planet", "starship", "quantum"],
        keys_ar: &["سايبربانك", "روبوت", "فضاء", "مجرة", "سفينة", "فضائي", "مستقبلي", "نيون", "هولوغرام", "رائد", "كوكب", "خيال علمي", "ذكاء اصطناعي"],
        subj_en: &["a neon-lit cyberpunk street in the rain", "a colossal robot standing in a futuristic city", "an astronaut gazing at a colorful nebula", "a sleek spaceship orbiting a glowing planet", "a holographic market in a night city", "a lone android in a misty industrial alley"],
        subj_ar: &["شارع سايبربانك مضاء بالنيون تحت المطر", "روبوت عملاق يقف في مدينة مستقبلية", "رائد فضاء يتأمل سديمًا ملونًا", "سفينة فضاء أنيقة تدور حول كوكب متوهج", "سوق هولوغرامي في مدينة ليلية", "إنسان آلي وحيد في زقاق صناعي ضبابي"],
        twist_en: &["rain-slicked reflections", "glowing neon signs", "volumetric fog", "holographic interface details", "cinematic wide shot", "cool cyan and magenta palette"],
        twist_ar: &["انعكاسات على أرض مبللة بالمطر", "لافتات نيون متوهجة", "ضباب حجمي", "تفاصيل واجهة هولوغرامية", "لقطة سينمائية واسعة", "ألوان سماوية وأرجوانية باردة"],
        def_style: ("cyberpunk concept art", "فن مفاهيمي سايبربانك"),
        def_light: ("neon lighting", "أضواء نيون"),
    },
    // 6 — city / architecture
    CatDef {
        keys_en: &["city", "cityscape", "street", "skyline", "building", "buildings", "tower", "bridge", "lighthouse", "village", "town", "house", "cabin", "cathedral", "mosque", "japan", "tokyo", "paris", "cafe", "bookstore", "window", "alley", "architecture"],
        keys_ar: &["مدينة", "شارع", "مبنى", "مباني", "برج", "جسر", "منارة", "قرية", "منزل", "كوخ", "كاتدرائية", "مسجد", "يابان", "طوكيو", "باريس", "مقهى", "مكتبة", "زقاق", "معمار"],
        subj_en: &["a lighthouse on a rocky coast at dusk", "a narrow cobblestone street in an old town", "a cozy cabin by a frozen lake", "a futuristic skyline reflected in a river", "a rainy Tokyo alley with glowing signs", "a quiet European village at sunrise"],
        subj_ar: &["منارة على ساحل صخري عند الغسق", "شارع ضيق مرصوف بالحجارة في بلدة قديمة", "كوخ دافئ بجانب بحيرة متجمدة", "أفق مدينة مستقبلية ينعكس على نهر", "زقاق طوكيو ممطر بلافتات متوهجة", "قرية أوروبية هادئة عند الشروق"],
        twist_en: &["warm glowing windows", "wet street reflections", "birds in the sky", "detailed brick textures", "long exposure light trails", "soft evening haze"],
        twist_ar: &["نوافذ متوهجة بدفء", "انعكاسات على شارع مبلل", "طيور في السماء", "تفاصيل طوب دقيقة", "خطوط ضوء بتعريض طويل", "ضباب مسائي ناعم"],
        def_style: ("cinematic cityscape photography", "تصوير مدن سينمائي"),
        def_light: ("twilight glow", "وهج الغسق"),
    },
    // 7 — art / abstract
    CatDef {
        keys_en: &["ink", "ink wash", "watercolor", "oil painting", "sketch", "pencil", "charcoal", "line art", "calligraphy", "abstract", "geometric", "surreal", "minimalist", "ukiyo-e", "painting", "illustration", "canvas", "brushstroke", "art nouveau", "gradient"],
        keys_ar: &["حبر", "ألوان مائية", "زيتية", "رسم", "قلم رصاص", "فحم", "خط عربي", "تجريدي", "هندسي", "سريالي", "بسيط", "لوحة", "فرشاة", "تدرجات"],
        subj_en: &["an abstract composition of flowing shapes", "a minimalist line art landscape", "a watercolor dreamscape with soft gradients", "an oil painting of a sunlit street", "a geometric kaleidoscope of colors", "an ink wash painting of mountains and mist"],
        subj_ar: &["تكوين تجريدي من أشكال متدفقة", "منظر طبيعي بسيط بالخطوط", "مشهد حالم بالألوان المائية وتدرجات ناعمة", "لوحة زيتية لشارع مغمور بالشمس", "مشهد هندسي بألوان متداخلة", "لوحة حبر لجمال الجبال والضباب"],
        twist_en: &["bold brush strokes", "delicate ink splashes", "rich color gradients", "negative space composition", "subtle paper texture", "layered translucent washes"],
        twist_ar: &["ضربات فرشاة جريئة", "رشّات حبر رقيقة", "تدرجات لونية غنية", "تكوين بمساحات فارغة", "ملمس ورق خفيف", "طبقات شفافة متراكبة"],
        def_style: ("fine art", "فنون جميلة"),
        def_light: ("soft studio lighting", "إضاءة استوديو ناعمة"),
    },
    // 8 — food
    CatDef {
        keys_en: &["coffee", "cake", "pizza", "burger", "sushi", "ramen", "tea", "dessert", "fruit", "strawberry", "chocolate", "dish", "meal", "drink", "bakery", "bread", "iced coffee", "matcha", "pancake", "donut", "juice", "cup"],
        keys_ar: &["قهوة", "كعكة", "بيتزا", "برجر", "سوشي", "رامن", "شاي", "حلوى", "فاكهة", "فراولة", "شوكولاتة", "طبق", "طعام", "مشروب", "مخبز", "خبز", "بانكيك", "دونات", "عصير", "كوب"],
        subj_en: &["a steaming cup of coffee on a wooden table", "a stack of fluffy pancakes with berries", "a slice of chocolate cake with glossy frosting", "a colorful sushi platter", "a creamy iced matcha latte", "freshly baked bread in a cozy bakery"],
        subj_ar: &["كوب قهوة يتصاعد منه البخار على طاولة خشبية", "طبقات بانكيك هشة مع التوت", "قطعة كعكة شوكولاتة بطبقة لامعة", "طبق سوشي ملون", "ماتشا مثلجة كريمية", "خبز طازج في مخبز دافئ"],
        twist_en: &["soft window light", "shallow depth of field", "steam rising gently", "top-down flat lay", "cozy cafe background", "rustic wooden setting"],
        twist_ar: &["ضوء نافذة ناعم", "عمق ميداني ضحل", "بخار يتصاعد بلطف", "لقطة من الأعلى", "خلفية مقهى دافئة", "طاولة خشبية ريفية"],
        def_style: ("food photography", "تصوير طعام"),
        def_light: ("soft window light", "ضوء نافذة ناعم"),
    },
    // 9 — generic / creative fallback (always last; no keys)
    CatDef {
        keys_en: &[],
        keys_ar: &[],
        subj_en: &["a dreamlike scene that blends fantasy and reality", "an imaginative illustration full of surprising details", "a striking composition with bold colors"],
        subj_ar: &["مشهد حالم يمزج الخيال بالواقع", "رسم توضيحي خيالي مليء بتفاصيل مفاجئة", "تكوين لافت بألوان جريئة"],
        twist_en: &["intricate background details", "dramatic composition", "depth of field", "soft bokeh", "vibrant color palette", "volumetric fog"],
        twist_ar: &["تفاصيل خلفية دقيقة", "تكوين درامي", "عمق ميداني", "بوكيه ناعم", "لوحة ألوان نابضة", "ضباب حجمي"],
        def_style: ("digital art", "فن رقمي"),
        def_light: ("soft light", "ضوء ناعم"),
    },
];

const STOPWORDS: &[&str] = &[
    // English
    "a", "an", "the", "of", "in", "on", "at", "to", "for", "with", "and", "or", "but", "by", "from", "into", "over", "under", "between", "through", "is", "are", "was", "were", "be", "been", "being", "this", "that", "these", "those", "it", "its", "as", "very", "super", "most", "more", "best", "top", "new", "old", "style", "photo", "image", "picture", "art", "artwork", "illustration", "painting", "drawing", "render", "rendering", "quality", "detailed", "detail", "details", "resolution", "background", "masterpiece", "award", "winning", "focus", "sharp", "high", "ultra", "highly", "extremely", "8k", "4k", "uhd", "hd", "beautiful", "stunning", "amazing", "gorgeous", "great", "nice", "cool", "one", "some", "about", "around", "like", "look", "looking", "shot", "view", "scene", "close", "up", "wide", "angle", "night", "light", "lighting", "glow", "sun", "style", "atmosphere", "mood", "featuring", "poster", "retro", "vintage", "minimalist", "minimal", "abstract", "surreal", "dreamlike", "cartoon", "comic", "photorealistic", "realistic", "cinematic", "anime", "watercolor", "ink", "wash", "pixel", "3d", "left", "right", "day", "time", "world", "life", "hot", "cold", "big", "small", "little", "young", "sweet", "bright", "dark", "huge", "giant", "full", "empty", "open", "long", "short", "tall", "deep", "high", "low", "soft", "hard", "cute", "red", "blue", "green", "black", "white", "dark", "howling", "majestic", "glowing", "floating", "resting", "standing", "smiling", "curious", "wise", "lonely", "ancient", "wild", "snowy", "rainy", "sunlit", "neon-lit", "wind-blown", "modern", "traditional", "narrow", "fluffy", "steaming", "freshly", "baked", "glossy", "colorful", "winding", "hidden", "distant", "lush", "giant", "colossal", "sleek", "lone", "frozen", "misty", "pastel", "cherry", "blossom", "blossoms", "kawaii", "northern", "lights", "watching", "gazing", "looking", "perched", "catching", "reflected", "orbiting", "rising", "stack", "slice", "platter", "grassy", "steam", "rising", "rising",
    // Arabic
    "في", "من", "على", "إلى", "عن", "مع", "هذا", "هذه", "ذلك", "تلك", "التي", "الذي", "الذين", "أو", "ثم", "كما", "بين", "تحت", "فوق", "حول", "عند", "بعد", "قبل", "خلال", "ضد", "كل", "بعض", "أي", "ما", "لا", "لم", "لن", "إن", "أن", "كان", "كانت", "تكون", "هو", "هي", "هم", "نحن", "أنا", "أنت", "بأسلوب", "أسلوب", "ستايل", "صورة", "صور", "رسمة", "خلفية", "جودة", "دقة", "تفاصيل", "عالية", "عالي", "جميلة", "جميل", "رائعة", "رائع", "جدا", "جدًا", "فن", "فنية", "فني", "لوحة", "رسم", "رسمة", "مشهد", "منظر", "لقطة", "وضعية", "أجواء", "ضوء", "إضاءة", "ألوان", "لون", "بسيط", "بسيطة", "حالم", "حالمة", "ساحر", "ساحرة", "هادئ", "هادئة", "ملحمي", "ملحمية", "درامي", "درامية", "غامض", "غامضة", "دافئ", "دافئة", "واقعي", "واقعية", "سينمائي", "سينمائية", "أنمي", "مانغا", "حبر", "مائية", "زيتية", "رقمي", "إضاءة", "وهج", "ظلال", "أشعة", "ساخن", "ساخنة", "بارد", "باردة", "كبير", "كبيرة", "صغير", "صغيرة", "قديم", "قديمة", "جديد", "جديدة", "ملون", "ملونة", "لطيف", "لطيفة", "حلو", "حلوة", "طويل", "طويلة", "قصير", "عميق", "واسع", "واسعة", "أبيض", "أسود", "أحمر", "أزرق", "أخضر", "ثوبًا", "بإضاءة", "قطعة", "منه", "بجانب", "ترتدي", "يتصاعد", "تصاعد", "خشبي", "خشبية", "مرصعة", "متراكبة", "مخفي", "متعرج", "مغطاة", "ضبابي", "ضبابية", "وردي", "ذهبي", "ذهبية", "فضي", "فضية", "قديمة", "أوروبية", "يابانية", "عربية", "تقليدي", "تقليدية", "تقليديًا", "مطرزة", "متطاير", "متوهجة", "متوهج", "عملاق", "ضخم", "هادئ", "واسعة", "كبيرة", "تصوير", "صخري", "صخرية", "متجمدة", "بخار", "صينية", "ملونة", "مستريح", "فضولية", "حكيمة",
];

fn is_stop(t: &str) -> bool {
    STOPWORDS.iter().any(|s| *s == t)
}

/// Every word that belongs to the style / lighting / mood / quality / twist vocabulary.
/// Those are handled by the modifier pools, so they must not leak into the "personal nouns" list.
fn lexicon_blocked() -> Vec<String> {
    let mut b: Vec<String> = Vec::new();
    let mut add = |s: &str| {
        for t in tokens_lower(s) {
            if !b.contains(&t) {
                b.push(t);
            }
        }
    };
    for m in STYLES.iter().chain(LIGHTS.iter()).chain(MOODS.iter()).chain(QUALITIES.iter()) {
        for k in m.0 {
            add(k);
        }
        for k in m.1 {
            add(k);
        }
        add(m.2);
        add(m.3);
    }
    for (en, ar) in GENERIC_TWISTS {
        add(en);
        add(ar);
    }
    for c in CATS {
        for s in c.twist_en.iter().chain(c.twist_ar.iter()) {
            add(s);
        }
        for s in [c.def_style.0, c.def_style.1, c.def_light.0, c.def_light.1] {
            add(s);
        }
    }
    b
}

fn join_en(v: &[String]) -> String {
    match v.len() {
        0 => String::new(),
        1 => v[0].clone(),
        2 => format!("{} and {}", v[0], v[1]),
        _ => format!("{}, {} and {}", v[0], v[1], v[2]),
    }
}
fn join_ar(v: &[String]) -> String {
    match v.len() {
        0 => String::new(),
        1 => v[0].clone(),
        2 => format!("{} و{}", v[0], v[1]),
        _ => format!("{}، {} و{}", v[0], v[1], v[2]),
    }
}

fn pool_scores(hs: &[&PromptSample], norms: &[String], pool: &[ModDef]) -> Vec<(f32, usize)> {
    let n = hs.len();
    let mut out: Vec<(f32, usize)> = Vec::new();
    for (pi, m) in pool.iter().enumerate() {
        let mut sc = 0.0_f32;
        for (si, s) in hs.iter().enumerate() {
            let mut hit = false;
            for k in m.0 {
                if norms[si].contains(&format!(" {} ", k)) {
                    hit = true;
                    break;
                }
            }
            if !hit {
                for k in m.1 {
                    if s.text.contains(k) {
                        hit = true;
                        break;
                    }
                }
            }
            if hit {
                sc += sample_weight(n - 1 - si);
            }
        }
        if sc > 0.0 {
            out.push((sc, pi));
        }
    }
    out.sort_by(|a, b| b.0.partial_cmp(&a.0).unwrap_or(std::cmp::Ordering::Equal).then(a.1.cmp(&b.1)));
    out
}

/// Generate 3 personalized prompt suggestions from the user's prompt history.
/// Returns None when there is no history at all (caller falls back to the curated defaults).
pub fn generate_prompt_suggestions(history: &[PromptSample], ui_arabic: bool) -> Option<Vec<String>> {
    let mut hs: Vec<&PromptSample> = history.iter().filter(|s| !s.text.trim().is_empty()).collect();
    hs.sort_by_key(|s| s.ts);
    if hs.len() > 200 {
        let start = hs.len() - 200;
        hs.drain(0..start);
    }
    let n = hs.len();
    if n == 0 {
        return None;
    }
    let ar_n = hs.iter().filter(|s| has_arabic(&s.text)).count();
    let ar = if ar_n * 2 >= n {
        true
    } else if ar_n == 0 {
        false
    } else {
        ui_arabic
    };
    let norms: Vec<String> = hs.iter().map(|s| format!(" {} ", norm_en(&s.text))).collect();
    let generic_idx = CATS.len() - 1;

    // ---- category scores ----
    let mut cat_scores = vec![0.0_f32; CATS.len()];
    for (ci, c) in CATS.iter().enumerate() {
        if c.keys_en.is_empty() {
            continue;
        }
        let mut sc = 0.0_f32;
        for (si, s) in hs.iter().enumerate() {
            let mut hit = false;
            for k in c.keys_en {
                if norms[si].contains(&format!(" {} ", k)) {
                    hit = true;
                    break;
                }
            }
            if !hit {
                for k in c.keys_ar {
                    if s.text.contains(k) {
                        hit = true;
                        break;
                    }
                }
            }
            if hit {
                sc += sample_weight(n - 1 - si);
            }
        }
        cat_scores[ci] = sc;
    }
    let mut ranked: Vec<usize> = (0..CATS.len()).filter(|&i| cat_scores[i] > 0.0).collect();
    ranked.sort_by(|&a, &b| cat_scores[b].partial_cmp(&cat_scores[a]).unwrap_or(std::cmp::Ordering::Equal).then(a.cmp(&b)));

    // ---- modifier pools ----
    let styles = pool_scores(&hs, &norms, STYLES);
    let lights = pool_scores(&hs, &norms, LIGHTS);
    let moods = pool_scores(&hs, &norms, MOODS);
    let quals = pool_scores(&hs, &norms, QUALITIES);

    // ---- distinctive personal tokens (weighted word frequency, modifiers excluded) ----
    let blocked = lexicon_blocked();
    let mut wf: std::collections::HashMap<String, f32> = std::collections::HashMap::new();
    for (si, s) in hs.iter().enumerate() {
        let w = sample_weight(n - 1 - si);
        for tok in tokens_lower(&s.text) {
            let len = tok.chars().count();
            if len < 3 || is_stop(&tok) || blocked.iter().any(|b| *b == tok) || tok.chars().all(|c| c.is_ascii_digit()) {
                continue;
            }
            *wf.entry(tok).or_insert(0.0) += w;
        }
    }
    let mut toks: Vec<(f32, String)> = wf.into_iter().map(|(t, w)| (w, t)).collect();
    toks.sort_by(|a, b| b.0.partial_cmp(&a.0).unwrap_or(std::cmp::Ordering::Equal).then(a.1.cmp(&b.1)));
    if let Some((top_w, _)) = toks.first().map(|(w, t)| (*w, t.clone())) {
        toks.retain(|(w, _)| *w >= top_w * 0.34);
    }
    // unique tokens by lowercase, keep the most weighted first, limit 10
    let mut seen: Vec<String> = Vec::new();
    let mut fav: Vec<String> = Vec::new();
    for (_, tk) in toks.into_iter() {
        if !seen.contains(&tk) {
            seen.push(tk.clone());
            fav.push(tk);
        }
        if fav.len() >= 10 {
            break;
        }
    }

    if ranked.is_empty() && styles.is_empty() && lights.is_empty() && moods.is_empty() && fav.len() < 2 {
        return None;
    }

    let seed = n;
    // stay strictly on the user's favourite categories: primary, then secondary, then third
    // (or repeat the top ones) — never drift to an unrelated category.
    let primary = ranked.first().copied().unwrap_or(generic_idx);
    let second = ranked.get(1).copied().unwrap_or(primary);
    let third = ranked.get(2).copied().unwrap_or(second);
    let cat_for = [primary, second, third];

    let style_pick = |k: usize, ci: usize| -> String {
        let cat = &CATS[ci];
        if !styles.is_empty() {
            let idx = match k {
                0 => 0,
                1 => {
                    if styles.len() > 1 {
                        1
                    } else {
                        0
                    }
                }
                _ => {
                    if styles.len() > 2 {
                        2
                    } else {
                        0
                    }
                }
            };
            let m = &STYLES[styles[idx].1];
            if ar {
                m.3.to_string()
            } else {
                m.2.to_string()
            }
        } else if ar {
            cat.def_style.1.to_string()
        } else {
            cat.def_style.0.to_string()
        }
    };
    let light_pick = |k: usize, ci: usize| -> String {
        let cat = &CATS[ci];
        if !lights.is_empty() {
            let idx = match k {
                0 => 0,
                1 => {
                    if lights.len() > 1 {
                        1
                    } else {
                        0
                    }
                }
                _ => {
                    if lights.len() > 2 {
                        2
                    } else {
                        0
                    }
                }
            };
            let m = &LIGHTS[lights[idx].1];
            if ar {
                m.3.to_string()
            } else {
                m.2.to_string()
            }
        } else if ar {
            cat.def_light.1.to_string()
        } else {
            cat.def_light.0.to_string()
        }
    };
    let mood_pick = |k: usize, fallback_en: &str, fallback_ar: &str| -> String {
        if !moods.is_empty() {
            let idx = match k {
                0 => 0,
                1 => {
                    if moods.len() > 1 {
                        1
                    } else {
                        0
                    }
                }
                _ => {
                    if moods.len() > 2 {
                        2
                    } else {
                        0
                    }
                }
            };
            let m = &MOODS[moods[idx].1];
            if ar {
                m.3.to_string()
            } else {
                m.2.to_string()
            }
        } else if ar {
            fallback_ar.to_string()
        } else {
            fallback_en.to_string()
        }
    };
    let quality_pick = |k: usize| -> String {
        if !quals.is_empty() {
            let idx = match k {
                0 => 0,
                1 => {
                    if quals.len() > 1 {
                        1
                    } else {
                        0
                    }
                }
                _ => {
                    if quals.len() > 2 {
                        2
                    } else {
                        0
                    }
                }
            };
            let m = &QUALITIES[quals[idx].1];
            if ar {
                m.3.to_string()
            } else {
                m.2.to_string()
            }
        } else if k == 0 {
            if ar {
                "تفاصيل فائقة الدقة، تحفة فنية".to_string()
            } else {
                "ultra detailed, masterpiece".to_string()
            }
        } else if ar {
            "عالي التفاصيل".to_string()
        } else {
            "highly detailed".to_string()
        }
    };

    // lower-cased history set for duplicate avoidance
    let hist_lower: Vec<String> = hs.iter().map(|s| s.text.trim().to_lowercase()).collect();

    // pick a subject for category `ci`; if the user has favourite words that appear in a
    // subject of this category, rotate through those first (strong personalization).
    let subject_for = |ci: usize, k: usize, attempt: usize| -> String {
        let pool: &[&str] = if ar { CATS[ci].subj_ar } else { CATS[ci].subj_en };
        if pool.is_empty() {
            return String::new();
        }
        let mut matched: Vec<usize> = Vec::new();
        for (i, s) in pool.iter().enumerate() {
            let sl = s.to_lowercase();
            if fav.iter().any(|t| sl.contains(t.as_str()) || s.contains(t.as_str())) {
                matched.push(i);
            }
        }
        if !matched.is_empty() {
            pool[matched[(seed + k + attempt) % matched.len()]].to_string()
        } else {
            pool[(seed + k * 3 + attempt) % pool.len()].to_string()
        }
    };

    let mut built: Vec<String> = Vec::new();
    for k in 0..3usize {
        let ci = cat_for[k];
        let cat = &CATS[ci];
        let style = style_pick(k, ci);
        let light = light_pick(k, ci);
        let def_mood = if ci == 0 {
            ("whimsical", "مرحة")
        } else if ci == 4 {
            ("mystical", "غامضة")
        } else if ci == 5 {
            ("futuristic", "مستقبلية")
        } else {
            ("vivid", "نابضة")
        };
        let mood = mood_pick(k, def_mood.0, def_mood.1);
        let quality = quality_pick(k);

        let twist_pool_len = {
            let l = if ar { cat.twist_ar.len() } else { cat.twist_en.len() };
            if l == 0 {
                GENERIC_TWISTS.len()
            } else {
                l
            }
        };
        let twist_i = (seed + k * 3) % twist_pool_len.max(1);

        let mut candidate = String::new();
        for attempt in 0..10usize {
            let subj = subject_for(ci, k, attempt);
            let ti = (twist_i + attempt) % twist_pool_len.max(1);
            let twist = if cat.twist_en.is_empty() {
                let gt = GENERIC_TWISTS[ti % GENERIC_TWISTS.len()];
                if ar {
                    gt.1
                } else {
                    gt.0
                }
            } else if ar {
                cat.twist_ar[ti % cat.twist_ar.len()]
            } else {
                cat.twist_en[ti % cat.twist_en.len()]
            };
            // personal details woven into this suggestion (up to 2 favourite words not already in the subject)
            let mut details: Vec<String> = Vec::new();
            if !fav.is_empty() {
                let subj_l = subj.to_lowercase();
                let mut idx = if k == 0 { 0 } else { (seed + k) % fav.len() };
                let mut tries = 0usize;
                while details.len() < 2 && tries < fav.len() * 2 {
                    let tk = &fav[idx % fav.len()];
                    if !subj_l.contains(tk.as_str()) && !details.iter().any(|d| d == tk) {
                        details.push(tk.clone());
                    }
                    idx += 1;
                    tries += 1;
                }
            }
            let mut parts: Vec<String> = Vec::new();
            parts.push(subj.to_string());
            parts.push(style.clone());
            parts.push(light.clone());
            if ar {
                parts.push(format!("أجواء {mood}"));
            } else {
                parts.push(format!("{mood} atmosphere"));
            }
            parts.push(twist.to_string());
            if !details.is_empty() {
                if ar {
                    parts.push(format!("مع {}", join_ar(&details)));
                } else {
                    parts.push(format!("featuring {}", join_en(&details)));
                }
            }
            if !quality.is_empty() {
                parts.push(quality.clone());
            }
            candidate = parts.join(if ar { "، " } else { ", " });
            let cl = candidate.trim().to_lowercase();
            let dup = hist_lower.iter().any(|h| *h == cl) || built.iter().any(|b| b.trim().to_lowercase() == cl);
            if !dup {
                break;
            }
        }
        built.push(candidate);
    }
    Some(built)
}
