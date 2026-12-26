//! [`Scene`]: what a screenshot draws.

#[cfg(doc)]
use super::*;

/// What a screenshot draws.
///
/// One variant per engine shader pair that has pixels of its own, because the
/// cross-backend comparison this feeds can only catch divergence in a shader it
/// actually ran — see the `screenshot` module docs.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum Scene {
    /// The sandbox's lit cube through [`ForwardRenderer`]: `mesh.slang` into an
    /// HDR target and `tonemap.slang` back out of it.
    ///
    /// The default, because it is the frame every caller of `screenshot` drew
    /// before there was anything to choose between.
    ///
    /// The pyramid beside it is the mesh pool's second resident, and it is here
    /// for the reason `screenshot`'s docs give: it is the only geometry in the
    /// tree at a non-zero base vertex, so it is the only thing this comparison
    /// can use to tell the four targets' `SV_VertexID` lowerings apart.
    ///
    /// **There are three of it**, and they are the same mesh at the same
    /// orientation differing in nothing but their material id — which is what
    /// makes this frame the observable for the material table. The three are
    /// one row and two single-column edits of it: see `TINTED_PYRAMID_AT`,
    /// whose row differs in its base-colour *factor*, and
    /// `TEXTURED_PYRAMID_AT`, whose row differs in its base-colour *texture*.
    /// One pair per column, so neither column's evidence is the other's.
    #[default]
    Cube,
    /// The LOD plan's (`docs/rendering.md`) dunes patch through
    /// [`ForwardRenderer`], seen from its own near edge.
    ///
    /// **The scene that proves a device with no amplification stage can draw a
    /// cluster DAG at all.** [`Scene::Cube`]'s three residents are flat meshes,
    /// so a renderer whose level selection picked nothing — or picked a level it
    /// then failed to draw — produces that frame unchanged. This one is the only
    /// geometry in the tree with a hierarchy, so on the two indirect tails every
    /// triangle of it arrives through a level `draw_gen.slang` chose.
    ///
    /// The camera is `DUNES_CAMERA_AT`: at the patch's near edge, low, looking
    /// along it as it recedes — which is where the near end and the far end are
    /// tens of times apart in distance and the metric has something to say.
    Dunes,
    /// Four sprites over three [`SpriteRenderer`] batches: `sprite.slang`.
    Sprite,
    /// The lighting plan's (`docs/rendering.md`) light list: the cube scene's
    /// geometry under three coloured **point** lights and a sun turned down far
    /// enough that they are what is lighting it.
    ///
    /// The scene clustered-forward lighting is graded on, and it is
    /// deliberately the same geometry as [`Scene::Cube`]: the two goldens
    /// differ in the light list and in nothing else, so a diff between them is
    /// the feature rather than a new arrangement of objects.
    Lights,
    /// The **spot** light: one cone of light on a flat floor, seen from
    /// straight above.
    ///
    /// **The only frame in the tree that draws a cone.** [`Scene::Lights`] is
    /// three point lights, so `mesh.slang`'s `spot_cone` compiled to all four
    /// targets and lit no pixel anywhere — and a cone test with its sign
    /// inverted, its two angles the wrong way round, or a step where its ramp
    /// should be draws a plausible picture in each case and passes every other
    /// golden here unchanged.
    ///
    /// The geometry is the cube alone, scaled into a floor, because what this
    /// scene needs is a surface for the cone to land on and nothing else in the
    /// frame to read the shape off instead. See `screenshot`'s `spot_camera` for
    /// why the camera looks straight down and `SPOT_HEIGHT` for what the light's
    /// height buys the pixel assertions.
    Spot,
    /// The shadows plan's (`docs/rendering.md`) **shadowed spot**:
    /// [`Scene::Spot`]'s floor and cone with an object standing in the light.
    ///
    /// **The only frame in the tree where a light other than the sun occludes.**
    /// A shadow map that is never written, never sampled, or sampled through a
    /// matrix that disagrees with the one it was rendered with all produce a
    /// plainly plausible picture here — an evenly lit pool — so the assertions
    /// in `tests/render_e2e.rs` are about *where* the dark region is, and
    /// `crcbl-vk`'s spot suite is what moves the caster and watches it follow.
    ///
    /// It is a scene of its own rather than an occluder added to [`Scene::Spot`]
    /// for two reasons, and the first is the stronger: that scene's assertions
    /// are a radial profile out from the frame's centre through the cone's
    /// penumbra, and an object in the middle of it destroys exactly the
    /// measurement it exists to make. The second is that its golden would have
    /// had to be re-blessed for a feature it is not evidence about.
    ///
    /// The camera looks straight down and the light comes in at 45°, which is
    /// the arrangement that separates the shadow from the caster: with both
    /// overhead the shadow hides under the object that casts it. See
    /// `spot_shadow_camera` and `SPOT_SHADOW_LIGHT_AT`.
    SpotShadow,
    /// The **shadowed point light**: one light low over a floor with a caster
    /// on either side of it, seen from above.
    ///
    /// **The only frame in the tree where one light occludes in more than one
    /// direction**, and that is the whole of what it is for. A point light's map
    /// is six atlas tiles and the fragment stage picks one of them from the
    /// direction to the light, so five of the six can be wrong — sampled from the
    /// neighbouring face, or from a fixed one — and the frame still has a shadow
    /// in it. The two casters are on *different* faces, so a frame that got the
    /// face selection wrong loses one of the two shadows while keeping the other,
    /// which `tests/render_e2e.rs` asserts side by side rather than one at a
    /// time.
    ///
    /// See `screenshot`'s `POINT_LIGHT_UP` for why the light is low — a light
    /// high over the floor puts every receiver on the `-Y` face and the scene
    /// stops distinguishing anything — and `POINT_CASTER_AT` for where the
    /// casters stand.
    PointShadow,
    /// The **rectangular area light**: a dark glossy floor under two strip
    /// lights, looked straight down at.
    ///
    /// **The only frame in the tree that draws a polygon's highlight, and the
    /// first that drew a fill light at all** — [`Scene::FillLight`] is the same
    /// experiment on the two punctual kinds. `mesh.slang`'s linearly
    /// transformed cosine path compiled to all four targets and lit no pixel in
    /// any golden here, and neither did the flag that takes a light's specular
    /// lobe away — a rectangle read as a point at its own centre, one whose `v`
    /// axis came out negated, or a fill flag wired to nothing draws a plausible
    /// picture in each case and leaves every other golden in this file
    /// untouched.
    ///
    /// It is `tests/mesh_e2e/area_light.rs`'s lighting set-up rather than a new
    /// one: the same strip, at the same half-extents and the same hue, over the
    /// same tighter lobe. What differs is that there are **two of them**,
    /// mirrored across the frame's axis and differing in exactly one field —
    /// one is a fill light and the other is not — so one frame carries both of
    /// that file's claims instead of a pair of frames it can only compare
    /// off-line. The two figures this scene does move are the ones its own
    /// framing forced, and each says so where it stands: `AREA_ALBEDO` and
    /// `AREA_RADIANCE`.
    ///
    /// # Why the mirror is exact
    ///
    /// The camera looks straight down the axis the strips are mirrored about,
    /// the floor is one flat plane, and the sun points **straight down** —
    /// [`Scene::Ao`]'s third reason, buying more here than a missing shadow.
    /// Two points mirrored across that axis are the same distance from the eye,
    /// carry the same normal, and take the same directional diffuse, the same
    /// ambient, the same occlusion, and the same Lambert and falloff from each
    /// of the two strips. The one term left that can separate them is the
    /// specular lobe the fill flag removes, which is what
    /// `tests/render_e2e.rs` measures — at the highlight's centre, along the
    /// rectangle's length, and across its width, because a point light wearing
    /// a rectangle's row passes the first two and fails the third.
    ///
    /// The floor is the cube through a **dark, glossy** row of this scene's own
    /// — see `AREA_ALBEDO`, which is where the darkness is argued and measured.
    /// Its roughness is `crcbl_render::scene::PYRAMID_ROUGHNESS`, the tighter
    /// lobe `tests/mesh_e2e/area_light.rs`'s `SLAB_MATERIAL` picked that row
    /// for: an area light's claim is about the *edge* of its highlight, and the
    /// neutral row's broad lobe smears a strip and a point into the same soft
    /// blob. See `screenshot`'s `area_camera` for the framing, `AREA_STRIP_AT`
    /// for where the strips hang, and `area_sun` for the sun that makes the
    /// mirror a control.
    AreaLight,
    /// The **fill flag on the two punctual kinds**: the same dark glossy floor
    /// under four lights — a point pair and a spot pair, each mirrored across
    /// the frame's axis and each differing in `fill` alone.
    ///
    /// **The only frame in the tree that draws a fill point light or a fill
    /// spot.** [`Scene::AreaLight`] is the flag's other picture and it draws the
    /// flag on a rectangle; `crcbl_shaders::light::FLAG_FILL` is kind-agnostic
    /// in `mesh.slang`, so a `Light::row` that set the bit for one kind and not
    /// the others — or a shading path that dropped the lobe on the rectangle's
    /// arm alone — draws that scene exactly right and this one wrong.
    ///
    /// It is that scene's floor, camera and sun rather than a second set of
    /// each: `area_scene` builds the floor, `AREA_ALBEDO` is where its darkness
    /// is argued and measured, `area_camera` is the framing and `area_sun` is
    /// the sun. What differs is the light list — see `fill_light_pairs`.
    ///
    /// # Why the mirror is exact
    ///
    /// Reflecting the scene about the plane `x = 0` maps this light list onto
    /// itself with `fill` swapped: every lit light lands on its own fill twin,
    /// at the same height, the same reach, the same colour and the same cone.
    /// So two mirrored floor points take the same total diffuse — the same sum
    /// in a different order — and, the camera being on that plane and the sun
    /// pointing straight down, the same ambient, the same occlusion and the same
    /// directional term. What is left is the specular lobe, which a fill light
    /// contributes nothing to, and `tests/render_e2e.rs` measures it at each lit
    /// light's highlight against that highlight's mirror.
    ///
    /// The one term the mirror does **not** carry by construction is the
    /// shadow: `crcbl_render::shadow::Selection` refuses a fill light a tile and
    /// hands its twin one. Nothing in this frame casts — the floor is the only
    /// geometry — so both halves are fully lit, and that is a claim rather than
    /// an assumption: `tests/render_e2e.rs` measures a mirrored pair of bands
    /// out where neither highlight reaches and holds them to a tolerance its
    /// own sweep set.
    FillLight,
    /// The **alpha-mask cutout** of the render-standards plan
    /// (`docs/rendering.md`): a masked plate floating over a small flat floor,
    /// under a sun tilted far enough that the plate's shadow lands clear of the
    /// plate's own footprint.
    ///
    /// **The only frame in the tree that discards a fragment.** Every other
    /// scene here shades an opaque surface, so every row's
    /// `crcbl_render::MaterialTable::mode` is `OPAQUE`, `mesh.slang`'s
    /// `alpha_masked` compiled to four targets and cut nothing anywhere, and the
    /// second depth-only pipeline `ForwardRenderer` builds is in no frame's
    /// masked partition and is recorded by no frame at all. A cutout is honoured in three passes and each of them can be wired
    /// to nothing on its own, so this scene separates the three into three
    /// regions of one picture rather than needing three frames:
    ///
    /// * **the colour pass** — the plate's cut half is not drawn, and the floor
    ///   is seen through it;
    /// * **the depth prepass** — the floor seen through the hole is *shaded*.
    ///   The colour pass tests `GreaterOrEqual` with depth writes off against
    ///   the prepass's depth, so a prepass that wrote the plate's whole
    ///   silhouette rejects the floor fragment behind the hole and the hole
    ///   reads as `crcbl_render::forward::SCENE_CLEAR` rather than as floor;
    /// * **the shadow atlas** — the plate's shadow on the floor carries the same
    ///   hole, because the cascade is drawn with that same pipeline.
    ///
    /// # The sun's tilt, and the arithmetic that set it
    ///
    /// The default sun is `(0.4, 0.8, 0.6)` normalised, which offsets a shadow
    /// by `h * (0.4, 0.6) / 0.8` for a caster at height `h` — `(0.375, 0.5625)`
    /// here, and the plate is `0.7` by `0.25`, so most of its shadow would land
    /// under the plate itself where nothing can read it. `alpha_sun` tilts to
    /// `(0, 1, 1)` instead: no `x` component at all, so the shadow moves purely
    /// along `-z` by exactly the caster's height and the mask's cut — which runs
    /// along `z` — is at the same `x` in the plate and in its shadow. At
    /// `ALPHA_PLATE_UP` the slab's shadow covers `z` in `-1.01 ..= -0.49` where
    /// the plate's own footprint is `-0.25 ..= 0.25`: near a quarter of a unit
    /// of lit floor between the two, which is the gap the bands in
    /// `tests/render_e2e.rs` are placed in.
    ///
    /// # What is in the frame, and why each piece is the size it is
    ///
    /// The floor is the cube on `spot_floor`'s plan — scaled and dropped so its
    /// `+Y` face is the plane `y = 0` — but at `ALPHA_FLOOR_SCALE` rather than
    /// that helper's, and the smaller floor is load-bearing: this scene's second
    /// claim needs a region the frame **never drew geometry into**, and a floor
    /// that runs past every edge leaves none. See `alpha_floor`.
    ///
    /// The plate is the same cube scaled flat and wide — see `ALPHA_PLATE_SCALE`
    /// — through a row carrying `crcbl_shaders::mesh::GpuMaterial::ALPHA_MODE_MASK`
    /// and `ALPHA_MASK_LAYER`, whose texels are half transparent and half
    /// opaque at the same RGB. **The same RGB is the point**: a golden in which
    /// the hole were a colour difference rather than an absence would pass every
    /// assertion below while the discard did nothing.
    ///
    /// The camera looks straight down, on `spot_camera`'s terms, so the floor is
    /// a plane at a known scale and a pixel maps to a floor position by a
    /// division.
    AlphaMask,
    /// **glTF's `doubleSided`** — back-face culling off, and the back face lit
    /// through a reversed normal.
    ///
    /// Three flat quads hanging over a floor, seen from straight above and lit
    /// by a sun at 45°. Every one of them is the same single mesh, and that mesh
    /// **faces down**: its authored normal is `-Y` and its winding puts its
    /// front face on the `-Y` side, so the camera and the sun are both behind
    /// it. What differs between the three is the material row and one transform.
    ///
    /// * **The culled one**, on the axis, through a single-sided row. The
    ///   rasteriser drops it in every pass, so the frame shows the floor where
    ///   it is and the floor under it carries no shadow.
    /// * **The double-sided one**, out along `-x`, through a row carrying
    ///   `crcbl_shaders::mesh::GpuMaterial::DOUBLE_SIDED`. It is drawn — that is
    ///   the cull mode — and it is **lit**, which is the reversed normal: a back
    ///   face shaded through its authored `-Y` normal has the sun behind it and
    ///   reads as the ambient term alone.
    /// * **The mirror**, out along `+x` at the same distance, through the
    ///   *single-sided* row and turned over by `double_sided_mirror` so its
    ///   front face is up. Nothing double-sided touches it: it is what a front
    ///   face at that orientation reads, and the double-sided quad has to match
    ///   it.
    ///
    /// # Why the mirror is the reference and not a number
    ///
    /// "Lit rather than ambient" is a threshold somebody has to choose. The
    /// mirror is the same mesh, the same material factors, the same height and
    /// the same distance from the frame's axis on the other side — and the sun
    /// has no `x` component, so under `x → -x` the Lambert term, the
    /// half-vector's `y` and therefore the whole lobe are unchanged. So the two
    /// quads must read the *same brightness*, and a build that drew the back
    /// face without reversing its normal reads the ambient term against a lit
    /// surface.
    ///
    /// # The shadow half, and why it needs an open quad
    ///
    /// A cull mode changes nothing about a closed solid's shadow: whichever face
    /// the light sees, some face of the slab is front-facing to it. An open quad
    /// is where it shows, and this one's front face is away from the sun — so
    /// the single-sided quads' shadows are the claim. The culled one casts
    /// **none**, the double-sided one casts one, and the mirror — whose front
    /// face is towards the sun — casts one as well, which is what says the
    /// shadow pass draws at all and that the difference is the side.
    ///
    /// # What is in the frame, and why each piece is the size it is
    ///
    /// The floor is [`Scene::AlphaMask`]'s exactly — the cube at
    /// `DOUBLE_FLOOR_SCALE`, dropped so its `+Y` face is the plane `y = 0` —
    /// and the camera and the sun are that scene's too, for its reasons: an
    /// overhead camera makes a pixel a floor position by a division, and a sun
    /// with no `x` component moves a shadow purely along `-z` so each quad's
    /// shadow is directly down-frame of it.
    ///
    /// Every quad's edge lands on an integer pixel column and row of the golden
    /// frame — see `DOUBLE_PLATE_HALF_X`, which is
    /// [`Scene::SpecularAa`]'s `SPECULAR_STRIP_PITCH` argument at this
    /// fixture's own scale.
    DoubleSided,
    /// **Specular antialiasing by roughness regularisation**, and the one frame
    /// in the tree whose normal field moves faster than the pixel grid samples
    /// it.
    ///
    /// A single flat plate seen through a long lens from straight above, with a
    /// conductor's material on it and the sun placed so its highlight lands on
    /// the plate. The plate is geometrically one plane; what varies is the
    /// *authored* vertex normal, and it varies in two ways across the two
    /// halves of the same mesh:
    ///
    /// * the **corrugated band**, `+z` of the centre line, whose normal swings
    ///   by `SPECULAR_SWING` every strip — and a strip is two pixels wide, so
    ///   the mirror direction crosses the sun twice inside distances the frame
    ///   cannot resolve. That is specular aliasing, and it is the one
    ///   aliasing the whole antialiasing ladder is silent about:
    ///   no coverage-based pass can average a signal the shading generated.
    /// * the **control band**, `-z` of it, one quad whose normal is constant.
    ///   `mesh.slang`'s `specular_aa_kernel` returns exactly zero there — one
    ///   normal at every corner interpolates to that same normal, so both
    ///   derivatives are exactly zero — and the band is what says the
    ///   regularisation costs an unregularised surface nothing at all.
    ///
    /// # Why a mesh and not a page
    ///
    /// `crcbl_render::scene::PAGE_EXTENT` is two texels a side and the page is
    /// read through a trilinear sampler, so tiling it tightly enough to alias
    /// is tiling it tightly enough that the mip chain hands the fragment a flat
    /// surface — correct filtering, and nothing left for a kernel to do. A
    /// vertex normal reaches the fragment through the rasteriser's interpolator
    /// instead, which has no such filter, so a mesh is the only fixture in this
    /// engine that can put the signal in front of the kernel at all.
    /// `specular_plate_mesh` is the geometry.
    ///
    /// # Why a conductor
    ///
    /// `metallic` of one removes the diffuse lobe *and* the ambient term, which
    /// multiplies the diffuse albedo — so every lit pixel of this plate is the
    /// specular lobe and nothing else. A band's mean is then the lobe's energy
    /// and its maximum over that mean is how badly the lobe was undersampled,
    /// which is what `tests/render_e2e.rs` reads.
    ///
    /// # What is deliberately switched off
    ///
    /// `RenderEffects::REFLECTIONS`, because
    /// [`crcbl_shaders::ssr::ROUGHNESS_CUTOFF`] is a half and this plate is
    /// smoother than that: a screen-space march would write its own answer into
    /// the very pixels both bands are read out of.
    ///
    /// [`crcbl_shaders::ssr::ROUGHNESS_CUTOFF`]: crate::shaders::ssr::ROUGHNESS_CUTOFF
    SpecularAa,
    /// The ambient-occlusion plan's (`docs/rendering.md`) **screen-space
    /// ambient occlusion**: the inside of a box, looked straight down into, lit
    /// almost entirely by ambient.
    ///
    /// **The only frame in the tree whose subject is a term that darkens nothing
    /// else.** AO multiplies `frame.ambient.rgb` alone, so a scene with a strong
    /// key light shows it as a rounding error: this one turns the sun down to a
    /// trace and leaves the ambient at full, which makes the floor's brightness
    /// very nearly the occlusion value itself.
    ///
    /// It is a scene of its own rather than an occluder added to
    /// [`Scene::Spot`], for [`Scene::SpotShadow`]'s two reasons and a third that
    /// is stronger than either: **the sun points straight down**. A vertical
    /// light casts no shadow from a vertical wall, so the two floor bands
    /// `tests/render_e2e.rs` compares receive identical direct light, identical
    /// ambient and identical Lambert — and the *only* thing left that can
    /// separate them is the occlusion term. Under any other light the
    /// measurement would be a shadow-map result wearing AO's name.
    ///
    /// The geometry is the open box alone — see
    /// `crcbl_shaders::mesh::OPEN_BOX_FACES`, whose five faces point inward —
    /// scaled by `ao_box` into a long narrow **trough**, so that its two long
    /// walls are in frame and its two ends are not. See `ao_camera` for why the
    /// view is straight down and `AO_RUN` for why the trough is not a square
    /// room.
    Ao,
    /// The reflections plan's (`docs/rendering.md`) **screen-space
    /// reflections**: a smooth floor with the plain pyramid standing on it,
    /// seen from just above the floor.
    ///
    /// **The case the technique is good at, and the one its determinism section
    /// asks a fixture for**: the reflected content is one large, flat, brightly
    /// lit object, so a driver picking the neighbouring tap at the crossing
    /// fetches very nearly the same colour. A fixture reflecting fine detail
    /// would make the golden a function of which pixel each rasteriser landed
    /// on.
    ///
    /// The floor is the cube through the **tinted** material row, which is the
    /// only row in the demo scene under the pass's roughness cutoff — see
    /// `crcbl_render::scene::PYRAMID_ROUGHNESS`. Everything else in this frame,
    /// the pyramid included, is the untinted row at exactly the cutoff and
    /// therefore weighs zero, so the reflection is the floor's and nothing
    /// else's.
    ///
    /// It is a scene of its own rather than a camera change to [`Scene::Spot`]
    /// for that reason alone: this needs a *smooth* floor, and that scene's is
    /// the neutral row whose whole job is to be what an instance shades through
    /// by omission.
    ///
    /// See `SSR_CAMERA_UP` for why the eye is low — a Fresnel term head-on is a
    /// twenty-fifth — and `ssr_sun` for why the sun has no X component, which is
    /// what makes the two bands beside the reflection its controls.
    Ssr,
    /// The sky **in a mirror**: a metallic floor to the horizon under an
    /// atmosphere with a low sun, looked at level.
    ///
    /// **The frame is one claim and the frame's own symmetry is what makes
    /// it.** The camera looks along `-Z` with no tilt, so the horizon is the
    /// middle row and two floor pixels at mirrored columns of one row reflect
    /// two directions with the *same* elevation and opposite azimuths. Every
    /// term the reflection is multiplied by is therefore equal at the two — the
    /// Fresnel pair, the split-sum's `DFG`, the roughness ramp — and so is
    /// [`crcbl_shaders::sky_prefilter`]'s convolution of the three bands, which
    /// is a function of the direction's `y` alone.
    ///
    /// So the gradient the reflection pass used to reflect an atmosphere with
    /// predicts those two bands as **exactly equal**, and the sky-view LUT does
    /// not: `atmosphere_mirror_sun` sits about 45° to the right of the camera's
    /// forward, so the right-hand band reflects the bright limb beside the sun
    /// and the left-hand one the sky nearly ninety degrees away from it.
    /// `tests/render_e2e.rs`'s `an_atmosphere_mirror_reflects_the_luts_limb` is
    /// what reads the ratio, and the fixture would have nothing to say about
    /// `ssr.slang`'s `sky_environment` without the mirroring.
    ///
    /// # Every measured pixel is the reflection and nothing else
    ///
    /// * The floor is **fully metallic**, so `mesh.slang`'s diffuse albedo is
    ///   exactly zero and neither the flat ambient, the probe grid nor the
    ///   sky's own L1 term can reach it.
    /// * Its light has zero colour and zero ambient — see
    ///   `atmosphere_mirror_sun` — so the specular lobe is zero too, and the
    ///   forward pass leaves the floor black.
    /// * The demo scene authors no probes, so `ssr.slang`'s probe fallback is
    ///   zero and the environment it adds is the sky alone.
    ///
    /// What is left in a floor pixel is `sky_environment × (f0·scale + bias)`,
    /// which is what makes an absolute comparison against the host's own
    /// `SkyView` possible rather than only a ratio.
    ///
    /// Nothing else stands on the floor: an object would be something a ray
    /// could hit, and what these bands are evidence about is the miss.
    AtmosphereMirror,
    /// [`Scene::AtmosphereMirror`]'s plate under a **gradient sky and no
    /// atmosphere**: the same white conductor to the horizon, the same level
    /// camera, the same light, and `crcbl_render::ForwardRenderer::set_sky`'s
    /// three authored bands where that scene has a marched LUT.
    ///
    /// **The frame `ssr.slang`'s early return had never been drawn in.**
    /// `sky_environment` returns `sky_prefiltered`'s bands before it reads the
    /// sky-view LUT whenever `camera.atmosphere.w` is
    /// [`crcbl_shaders::sky::ATMOSPHERE_OFF`](crate::shaders::sky::ATMOSPHERE_OFF),
    /// and that return is what makes a frame with no atmosphere byte-identical
    /// to the one it drew before the LUT existed rather than merely close.
    /// Nothing in the tree could see it: the only other reflective fixture
    /// without an atmosphere is [`Scene::Ssr`], whose sky is
    /// `crcbl_render::Sky::NONE`, so its bands are zero and a LUT that is also
    /// zero blends to the same zero whichever way the shader is written. This
    /// scene is the one that separates them — bands worth reflecting, and no
    /// atmosphere to reflect — so a `sky_environment` that read the LUT anyway
    /// darkens this floor by the share `sharpness_of` gives a near-mirror.
    ///
    /// # Every measured pixel is the reflection and nothing else
    ///
    /// [`Scene::AtmosphereMirror`]'s three reasons, unchanged and for the same
    /// arithmetic: the floor is fully metallic so no diffuse term reaches it,
    /// its light has no colour and no ambient so the specular lobe is zero, and
    /// the demo scene authors no probes so the environment is the sky alone.
    /// What is left in a floor pixel is `sky_prefiltered × (f0·scale + bias)`,
    /// which `tests/render_e2e.rs` predicts absolutely.
    GradientMirror,
    /// The post-processing plan's (`docs/rendering.md`) **bloom chain**: a flat
    /// floor with one small, very bright patch on it, looked straight down at.
    ///
    /// **The only frame in the tree with content above the display range that is
    /// not spread over the whole picture**, and that is the whole of what a
    /// threshold-free chain needs to show itself. The patch is one material row
    /// away from the floor it sits on — the same mesh, the same plane, the same
    /// normal, the same sun — differing only in a base-colour factor of
    /// `BLOOM_EMITTER_GAIN`, so it is HDR-bright while nothing else in the
    /// frame is and it lights nothing around it.
    ///
    /// **It sits off the frame's centre on the `+X` side**, which is what gives
    /// `tests/render_e2e.rs` its control: the camera looks straight down and the
    /// sun points straight down, so the point at `-x` mirroring a point at `+x`
    /// is the same distance from the eye, carries the same normal and takes
    /// exactly the same direct light, ambient and occlusion. Proximity to the
    /// patch is the only term left that can separate them, and proximity is what
    /// a bloom is.
    ///
    /// It is a scene of its own rather than a bright object added to
    /// [`Scene::Spot`], for [`Scene::Ao`]'s third reason: **the sun points
    /// straight down**, so no shadow and no falloff can be mistaken for a halo.
    /// A patch bright because a light is near it would light its neighbourhood
    /// too, and the ratio would be measuring the falloff.
    ///
    /// See `bloom_camera` for the framing and `BLOOM_BAND_AT` for where the
    /// bands sit.
    Bloom,
    /// The antialiasing plan's (`docs/rendering.md`) **antialiasing resolve**:
    /// one flat slab turned about the view axis, so its silhouette runs
    /// diagonally across a dark frame.
    ///
    /// **The only frame in the tree whose subject is an edge.** Every other
    /// fixture here is about a value — a cone's brightness, a corner's occlusion,
    /// a halo's reach — and a filter that runs over the whole image changes those
    /// by almost nothing. What it changes is the handful of pixels along a
    /// silhouette, so this scene is arranged to have one long silhouette, at a
    /// slope no axis and no diagonal special case covers, between two flat levels
    /// — see `screenshot`'s `AA_SLAB_TILT` and `aa_sun`.
    ///
    /// **Its golden cannot make the claim**, which is why `tests/render_e2e.rs`
    /// builds this scene twice through [`aa_forward`] instead. A resolve pass
    /// that copied its input would draw a frame with a clean hard edge in it, and
    /// a clean hard edge is what a golden of a slab looks like; only the same
    /// scene without the pass says which one this is.
    ///
    /// It draws with `RenderEffects::DEFAULT_STACK`, which carries
    /// [`crcbl_render::RenderEffects::ANTIALIASING`]: every frame in the tree is
    /// resolved. [`Scene::Bloom`] is the contrast — the lens is *not* in the
    /// default stack, so a fixture that wants it has to add it.
    Aa,
    /// The irradiance-probes plan's (`docs/rendering.md`) **irradiance
    /// probes**: the inside of a room, looked straight down into, lit by the
    /// probe grid and by nothing else at all.
    ///
    /// The floor has two broad, flat probe-lit regions separated by the grid's
    /// narrow interpolation interval. This keeps the fixture's probe-only mirror
    /// check while confining rasteriser disagreement to the transition instead of
    /// making the entire frame a smooth gradient.
    ///
    /// **The only built-in screenshot fixture that isolates the probe term.**
    /// The probes' data path landed with every existing golden byte-identical,
    /// which is exactly what an additive term that is everywhere zero looks
    /// like — so `mesh.slang`'s `probe_irradiance` and
    /// [`crcbl_shaders::probe::irradiance_at`](crate::shaders::probe::irradiance_at)
    /// were two implementations of one thing with nothing comparing them. This
    /// scene is what compares them: `tests/render_e2e.rs` evaluates the Rust
    /// mirror at the same world positions the device shaded and asserts the two
    /// agree, which needs a frame whose pixels are the probe term and a scene
    /// whose probes it can read. [`probe_grid`] is that scene's rows, public for
    /// that reason.
    ///
    /// # Every measured pixel is the probe term
    ///
    /// * `DirectionalLight::ambient` and its direct colour are exactly zero — see
    ///   `probe_sun` — so neither flat ambient, Lambert, nor the specular lobe can
    ///   contribute on any surface.
    /// * The measured bands are centred a full unit from every wall — twice
    ///   `crcbl_render::ForwardRenderer`'s occlusion radius — so `ssao.slang`
    ///   finds nothing within reach and the occlusion scaling is exactly one.
    ///
    /// What is left is `albedo × probe_irradiance`, which makes an absolute
    /// comparison against the Rust mirror possible rather than only a ratio.
    ///
    /// The geometry is the open box alone — the cube every other forward scene
    /// places is not here, because this frame's whole content is one floor under
    /// one authored environment. See `probe_room` for the room's shape and
    /// `probe_grid` for why the two probes differ in the *direction* their light
    /// arrives from and not in how much of it there is.
    Probes,
    /// `docs/plan/water.md` rung 1: **a still pool** over a floor with a deep
    /// and a shallow basin side by side, a sandy shore step at its far edge, a
    /// red post standing out of the deep basin, a sun and a gradient sky.
    ///
    /// The frame `crcbl_render`'s water passes are held to, and every part of
    /// the layout is there for one claim `tests/render_e2e.rs` reads as a
    /// relation between bands of this one frame — see [`still_pool_forward`]'s
    /// module for the layout and why each piece is where it is:
    ///
    /// * the tile floor reads **darker through the deep basin** than through
    ///   the shallow one at the mirrored point, which is the absorption;
    /// * the **shore step reads close to the dry sand** beside it, which is the
    ///   shoreline fade;
    /// * the deep basin **reflects more toward grazing** than head-on, which is
    ///   the Fresnel term over the sky;
    /// * the water just beyond the post does **not** take the post's red, which
    ///   is the refraction's in-front rejection.
    ///
    /// And the one that needs a second frame: the same scene with its body
    /// removed is bit for bit the scene never given one.
    StillPool,
    /// `docs/plan/grass.md` rung G1's field of card grass, and the first
    /// milestone of `docs/plan/sample/meadow.md`: a hillside of compute-
    /// generated cards under one wind, with a bare path down the middle.
    ///
    /// **The only frame in the tree drawn by an indirect draw whose instance
    /// count a compute pass wrote this frame.** The bucket draws the forward
    /// pass issues read counts `draw_gen.slang` wrote, but their *geometry* is
    /// a mesh a caller placed; every card here was placed by a hash, and a
    /// generation pass that produced nothing at all still draws a plausible
    /// picture — the ground, the sky and the path — which is why the claims in
    /// `tests/render_e2e/grass.rs` read the instance buffer and the draw
    /// arguments as well as the pixels.
    ///
    /// Four quadrants that differ in one thing each, so every claim is a
    /// comparison of two bands alike in everything else — see
    /// [`meadow_forward`]'s module for the layout:
    ///
    /// * the far half's cover is **dense** and the near half's **sparse**, so
    ///   the far tiles' instance counts stand above the near tiles';
    /// * the wind's intensity is full on `x < 0` and **exactly zero** on
    ///   `x > 0`, so every card on the calm side carries a lean of exactly
    ///   zero — the plan's "calm means still", as an equality;
    /// * the bare path between them is wider than the intensity layer's blend,
    ///   which is what makes that an equality rather than a threshold.
    ///
    /// And the one that needs a second frame: the same scene with its field
    /// removed is bit for bit the scene never given one.
    Meadow,
    /// `docs/plan/grass.md` rung G3's look: [`Scene::Meadow`]'s field with
    /// every blade row drawn as Acerola's shells, fins standing where the
    /// hillside is seen edge-on, and decision 4's stylised levers pulled.
    ///
    /// **A scene of its own rather than a change to [`Scene::Meadow`]**, for two
    /// reasons. The card golden is rung G1's claim and its cross-driver residue
    /// was measured against that picture; and the claims this scene is graded on
    /// are relations *between* the two looks of one field — the same placement
    /// read back from both, strands where a card field of that placement draws
    /// none — which need both frames to exist.
    ///
    /// The frame's claims are in `tests/render_e2e/grass_shells.rs`: the
    /// placement bit-identical to the card meadow's, calm shells upright to the
    /// pixel, and fins filling the far hillside the bare stack leaves open.
    MeadowShells,
    /// `docs/plan/grass.md` rung G2's realistic look: the meadow's hillside
    /// under a field of mesh blades — a Bézier per blade, fifteen vertices near
    /// the camera and seven past [`MEADOW_BLADE_LOD`]'s switch, which lands
    /// mid-frame so both levels and the band between them are in the picture,
    /// tilted, bowed, rounded, clumped and coloured by their clumps.
    ///
    /// **A scene of its own**, on [`Scene::MeadowShells`]' terms, and with a
    /// field of its own: four times as many cells over the same hillside —
    /// [`MEADOW_BLADE_TILES`] of [`MEADOW_BLADE_TILE_SIZE`] — and blades a
    /// couple of centimetres wide where a card is a tuft. The same cover map,
    /// ground, reach and wind as the card meadow, so the quadrants its claims
    /// compare are the same quadrants.
    ///
    /// The frame's claims are in `tests/render_e2e/grass_blades.rs`: the
    /// placement bit-identical across all three looks of this field, no pop
    /// where a blade crosses the level switch, edge-on blades at least a pixel
    /// wide, clumps a measured structure in the colours, and calm blades
    /// upright to the pixel.
    MeadowBlades,
    /// The GPU-driven rendering plan's (`docs/rendering.md`) occlusion cull,
    /// with something to cull: two walls across a floor, a field of crates
    /// between them, rows of pyramids behind the back one and a walker leaving
    /// the front one's shadow — frame [`OCCLUDERS_GOLDEN_FRAME`] of the camera
    /// path [`occluders_camera`] describes, drawn with the cull on.
    ///
    /// **One frame cannot show the cull hiding anything**: its first phase has
    /// no previous frame to test against. What the golden holds is the scene and
    /// the pipelines — every backend builds and runs the occlusion passes here —
    /// and `tests/mesh_e2e/occlusion_cull.rs` is where the path is walked and the
    /// frames with the cull on are held to the frames with it off.
    Occluders,
    /// Rectangles, an outline and glyph-atlas text through [`UiRenderer`]:
    /// `ui.slang`.
    Ui,
    /// The UI draw list's primitives through [`UiRenderer`]: two analytic
    /// rounded rectangles, a clipped image quad and a nine-slice, from pictures
    /// registered after the renderer was built — so the frame carries the image
    /// atlas's in-frame upload too. See [`ui_primitives_layout`] for what each
    /// part is for.
    UiPrimitives,
    /// The UI element tree through [`UiRenderer`]: nested flex rows and columns
    /// with gaps and padding, an absolutely positioned overlay and a clipped
    /// overflow, laid out by Taffy. See [`ui_tree_layout`] for what each part
    /// is for.
    UiTree,
    /// UI stylesheets through [`UiRenderer`]: a panel themed by custom
    /// properties, one of two buttons hovered by the scene's pointer, an id
    /// rule beating a later class rule, and labels that inherit their colour or
    /// fall back to one. See [`ui_style_layout`] for what each part is for.
    UiStyle,
    /// The UI's real fonts through [`UiRenderer`]: a paragraph wrapped to a
    /// fixed width, one word at two sizes, a kerned pair beside the same glyphs
    /// unkerned, and centred text, all in the committed font through the glyph
    /// atlas. See `ui_text_layout` for what each part is for.
    ///
    /// **Needs this crate's `parsed-font` feature**, which is what links the
    /// committed font at all; without it the scene is refused when it opens,
    /// with [`OffscreenError::Unusable`], rather than drawn in some other font.
    UiText,
    /// UI focus through [`UiRenderer`]: a scripted pad walks a grid of buttons,
    /// opens a modal and scrolls a list inside it to a row that starts out of
    /// view, and a step toward the grid is refused. See [`ui_focus_layout`] for
    /// what each part is for.
    UiFocus,
    /// The UI widget set through [`UiRenderer`]: a button, a checkbox, two
    /// sliders, a drag-value, two collapsing headers, a tree, a split pane and
    /// a virtualized list, styled by `default.css` and driven by a scripted
    /// pointer and pad. See [`ui_widgets_layout`] for what each part is for.
    UiWidgets,
    /// The UI's editor-grade surfaces through [`UiRenderer`]: a virtualized
    /// outliner scrolled to the row the pad walked to with one row selected, a
    /// tab strip showing one pane, and a dockable splitter layout whose outer
    /// divider a drag moved, styled by `default.css`. See [`ui_layout_layout`]
    /// for what each part is for.
    UiLayout,
    /// The UI's reflection-driven property inspector through [`UiRenderer`]:
    /// one row per field of a component, an open group beside a shut one, a
    /// three-component vector on one row through a per-type override, and a
    /// drag-value the script engaged and stepped past the end of its field's
    /// range, styled by `default.css`. See [`ui_inspector_layout`] for what
    /// each part is for.
    UiInspector,
    /// The UI's single-line text input through [`UiRenderer`]: an engaged input
    /// scrolled to the end of a long line, a selection a held drag is making, a
    /// placeholder and a masked value, styled by `default.css`. See
    /// [`ui_text_input_layout`] for what each part is for.
    UiTextInput,
}
